//! Signing in and out, and what follows the connection to the server coming and
//! going.

use super::AppView;
use super::widgets::primary;
use crate::api::{self, Client, Unauthorized, Unreachable};
use crate::images;
use crate::library;
use crate::store;
use crate::synced::{self, Synced};
use crate::text::{tr, tr_with};
use crate::theme::theme;
use crate::token;
use anyhow::Result;
use gpui::{AnyElement, Context, div, prelude::*, px, rgb};
use std::time::Duration;

/// How often to check whether an unreachable server is back.
const PROBE_INTERVAL: Duration = Duration::from_secs(15);

impl AppView {
    /// Continues the last session if its token is still there.
    pub(super) fn restore_session(&mut self, cx: &mut Context<Self>) {
        if self.config.server.is_empty() {
            return;
        }
        if !self.config.token.is_empty() {
            // Left in the database by an earlier version.
            self.save_token(cx);
            self.enter_saved(cx);
            return;
        }
        self.restoring = true;
        let saved = token::read(&self.config, cx);
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.restoring = false;
                match saved {
                    Ok(Some(token)) => {
                        this.config.token = token;
                        if !this.config.token.is_empty() {
                            this.enter_saved(cx);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        this.login_error =
                            Some(tr_with("Could not read the saved session: {0}", &[&error]))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Signs in with the server, account and token of the configuration.
    fn enter_saved(&mut self, cx: &mut Context<Self>) {
        let client = Client::new(
            &self.config.server,
            &self.config.token,
            &self.config.user_id,
            &self.config.device_id,
        );
        self.enter(client, cx);
    }

    /// Brings the saved token in line with the current one, or with there
    /// being none. One call at a time does the work and repeats it if the
    /// token changed meanwhile, so that the last change always wins.
    fn save_token(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.saving_token, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let Ok((token, work)) = this.update(cx, |this, cx| {
                    let token = this.config.token.clone();
                    let work = if token.is_empty() {
                        token::delete(&this.config, cx)
                    } else {
                        token::write(&this.config, cx)
                    };
                    (token, work)
                }) else {
                    return;
                };
                let result = work.await;
                let done = this.update(cx, |this, _| {
                    if this.config.token != token {
                        return false;
                    }
                    this.saving_token = false;
                    match result {
                        Ok(()) => store::forget_token(),
                        Err(error) => {
                            eprintln!("ferrofin: cannot update the saved token: {error}")
                        }
                    }
                    true
                });
                if !matches!(done, Ok(false)) {
                    return;
                }
            }
        })
        .detach();
    }

    pub(super) fn login(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let server = self.server.read(cx).text().to_string();
        let username = self.username.read(cx).text().to_string();
        let password = self.password.read(cx).text().to_string();
        if server.trim().is_empty() || username.trim().is_empty() {
            self.login_error = Some(tr("Enter a server address and a user name.").into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.login_error = None;
        cx.notify();

        let device_id = self.config.device_id.clone();
        let name = username.clone();
        let attempt = cx.background_spawn(async move {
            Client::login(&server, name.trim(), &password, &device_id)
        });
        cx.spawn(async move |this, cx| {
            let result = attempt.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(client) => {
                        if this.config.server != client.base
                            || this.config.user_id != client.user_id
                        {
                            // Another server or account: its library differs.
                            store::clear_library();
                            store::set_setting("last_sync", None);
                            synced::forget();
                        }
                        this.config.server = client.base.clone();
                        this.config.username = username.trim().to_string();
                        this.config.user_id = client.user_id.clone();
                        this.config.token = client.token.clone();
                        this.config.save_session();
                        this.save_token(cx);
                        this.password.update(cx, |field, cx| field.reset(cx));
                        this.enter(client, cx);
                    }
                    Err(error) => this.login_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn enter(&mut self, client: Client, cx: &mut Context<Self>) {
        self.player
            .update(cx, |player, _| player.set_client(Some(client.clone())));
        self.downloads.update(cx, |downloads, cx| {
            downloads.set_client(Some(client.clone()), cx)
        });
        self.client = Some(client.clone());

        self.start_sync(false, cx);
        self.refresh_views(cx);
        images::set_authorization(Some(client.auth_header()));
        // How much the connection to this server is trusted with.
        let limit = self.config.quality(&client.base);
        self.player
            .update(cx, |player, cx| player.set_limit(limit, cx));
        self.refresh_settings(cx);
        self.open_home(cx);
        self.listen(client, cx);
    }

    /// Has the server keep what was changed in the settings it holds.
    pub(super) fn send_settings(&mut self, cx: &mut Context<Self>) {
        self.exchange_settings(synced::send, cx);
    }

    /// Takes over the settings that the server holds for this account.
    fn refresh_settings(&mut self, cx: &mut Context<Self>) {
        self.exchange_settings(synced::refresh, cx);
    }

    fn exchange_settings(&mut self, exchange: fn(&Client) -> Result<bool>, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let work = cx.background_spawn(async move { exchange(&client) });
        cx.spawn(async move |this, cx| match work.await {
            Ok(false) => {}
            Ok(true) => {
                let _ = this.update(cx, |this, cx| {
                    let language = store::setting(Synced::AudioLanguage.key());
                    this.config.audio_language = language;
                    this.apply_audio_language(cx);
                    this.sorts = synced::sorts();
                    let missing = store::setting(Synced::MissingEpisodes.key());
                    this.config.missing_episodes = missing.is_some();
                    this.config.subtitle_language = store::setting(Synced::SubtitleLanguage.key());
                    this.config.subtitle_mode = store::setting(Synced::SubtitleMode.key());
                    this.apply_subtitles(cx);
                    let autoplay = store::setting(Synced::AutoPlay.key());
                    this.config.autoplay = autoplay.as_deref() != Some("0");
                    let autoplay = this.config.autoplay;
                    this.player
                        .update(cx, |player, _| player.set_autoplay(autoplay));
                    cx.notify();
                });
            }
            // What was changed here is sent the next time.
            Err(error) if error.is::<Unreachable>() => {}
            Err(error) => eprintln!("ferrofin: cannot exchange settings: {error}"),
        })
        .detach();
    }

    /// Loads the list of libraries shown in the sidebar.
    pub(super) fn refresh_views(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.views.is_empty() {
            self.views = library::saved_views();
        }
        let views = cx.background_spawn(async move { library::views(&client) });
        cx.spawn(async move |this, cx| {
            let views = views.await;
            let _ = this.update(cx, |this, cx| {
                match views {
                    Ok(views) => this.views = views.data,
                    Err(error) if error.is::<Unauthorized>() => this.session_expired(cx),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// While the server is unreachable, checks every so often whether it
    /// is back. Runs for the lifetime of the view.
    pub(super) fn watch_connection(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROBE_INTERVAL).await;
                let Ok(client) = this.update(cx, |this, _| {
                    api::is_offline().then(|| this.client.clone()).flatten()
                }) else {
                    break;
                };
                let Some(client) = client else {
                    continue;
                };
                if cx.background_spawn(async move { client.probe() }).await {
                    let _ = this.update(cx, |this, cx| this.came_online(cx));
                }
            }
        })
        .detach();
    }

    /// The "Retry" button: check the connection now instead of waiting.
    pub(super) fn retry_connection(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.checking_connection {
            return;
        }
        self.checking_connection = true;
        cx.notify();
        let probe = cx.background_spawn(async move { client.probe() });
        cx.spawn(async move |this, cx| {
            let online = probe.await;
            let _ = this.update(cx, |this, cx| {
                this.checking_connection = false;
                if online {
                    this.came_online(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The server answered again after being unreachable: send what was
    /// held back and refresh what is on screen.
    pub(super) fn came_online(&mut self, cx: &mut Context<Self>) {
        images::forget_failures(cx);
        // Also sends watch progress recorded while offline.
        self.start_sync(false, cx);
        self.refresh_settings(cx);
        self.refresh_views(cx);
        self.refresh_root(cx);
        cx.notify();
    }

    /// Copies the library's metadata into the database in the background
    /// when the saved copy is missing or stale.
    /// `force` syncs now even if the saved copy is still fresh.
    pub(super) fn start_sync(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.syncing {
            return;
        }
        self.syncing = true;
        let work = cx.background_spawn(async move {
            library::flush_pending(&client);
            if (force || library::sync_due())
                && let Err(error) = library::sync(&client)
            {
                eprintln!("ferrofin: library sync stopped: {error}");
            }
        });
        cx.spawn(async move |this, cx| {
            work.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                this.refresh_stats(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn logout(&mut self, cx: &mut Context<Self>) {
        if let Some(client) = self.client.clone() {
            cx.background_spawn(async move { client.logout() }).detach();
        }
        // Signing out on purpose also removes the saved library.
        store::clear_library();
        store::set_setting("last_sync", None);
        self.leave(cx);
    }

    /// Called when the server answers 401 to a request made with the saved
    /// token: drop the session and ask the user to sign in again.
    pub(super) fn session_expired(&mut self, cx: &mut Context<Self>) {
        if self.client.is_some() {
            self.leave(cx);
            self.login_error = Some(tr("Your session has expired. Please sign in again.").into());
        }
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.player.update(cx, |player, cx| {
            player.stop(cx);
            player.set_client(None);
        });
        self.downloads
            .update(cx, |downloads, cx| downloads.set_client(None, cx));
        self.config.token.clear();
        self.config.save_session();
        self.save_token(cx);
        self.client = None;
        self.live = None;
        self.refresh_due = None;
        images::set_authorization(None);
        self.login_error = None;
        self.views.clear();
        self.remembered.clear();
        self.edited.clear();
        self.dialog = None;
        self.item_menu = None;
        self.close_pages(cx);
        self.show_video = false;
        cx.notify();
    }

    pub(super) fn render_login(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(380.))
                    .p_6()
                    .rounded_lg()
                    .bg(rgb(theme().panel))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_xl().child(tr("Connect to Jellyfin")))
                    .child(self.server.clone())
                    .child(self.username.clone())
                    .child(self.password.clone())
                    .when_some(self.login_error.clone(), |form, error| {
                        form.child(div().text_color(rgb(theme().error)).child(error))
                    })
                    .child(
                        primary(
                            "login",
                            if self.busy {
                                tr("Signing in…")
                            } else {
                                tr("Sign in")
                            },
                        )
                        .flex()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| this.login(cx))),
                    ),
            )
            .into_any_element()
    }
}
