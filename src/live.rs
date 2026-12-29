//! The connection over which the server says by itself that something has
//! changed: a WebSocket, kept open on a thread of its own for as long as one
//! is signed in, and opened again whenever it is lost.
//!
//! Everything works without it. A server that refuses it, or a proxy that
//! lets no WebSocket through, only means that news is seen later.

use crate::api::{self, Client, UserData};
use anyhow::{Context, Result, anyhow};
use async_channel::{Receiver, Sender};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error, Message, WebSocket};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long to wait before connecting again: at first, and at most.
const RETRY: (Duration, Duration) = (Duration::from_secs(5), Duration::from_secs(120));
/// A connection that lasted so long counts as one that worked.
const STEADY: Duration = Duration::from_secs(60);
/// How long the thread may take to notice that it is no longer wanted.
const NOTICE: Duration = Duration::from_secs(5);
/// How often to say that this end is alive, until the server names the time
/// after which it gives up on one that is silent.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// What the server has to say.
#[derive(Debug, PartialEq)]
pub enum News {
    /// The connection stands. `missed` says that it, or the server, was
    /// gone before, so that there may be changes nobody was told of.
    Connected { missed: bool },
    /// What was watched, by item, here or on another device.
    Watched(Vec<Change>),
    /// Something was added to the libraries, changed in them or removed.
    LibraryChanged,
}

/// The new watch state of an item.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Change {
    pub item_id: String,
    #[serde(flatten)]
    pub state: UserData,
}

/// A message as this end understands it.
#[derive(Debug, PartialEq)]
enum Said {
    News(News),
    /// The server gives up on this end if it is silent for so long.
    AliveWithin(Duration),
    /// About something this app does not deal with.
    Other,
}

/// Keeps the connection up until it is dropped.
pub struct Live {
    stop: Arc<AtomicBool>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Connects to the server `client` is signed in to.
pub fn connect(client: Client) -> (Live, Receiver<News>) {
    let (sender, receiver) = async_channel::unbounded();
    let stop = Arc::new(AtomicBool::new(false));
    let live = Live { stop: stop.clone() };
    let run = move || keep_connected(&client, &stop, &sender);
    let thread = std::thread::Builder::new().name("live".into());
    if let Err(error) = thread.spawn(run) {
        eprintln!("ferrofin: cannot listen to the server: {error}");
    }
    (live, receiver)
}

fn keep_connected(client: &Client, stop: &AtomicBool, news: &Sender<News>) {
    let stopped = || stop.load(Ordering::Relaxed);
    let mut wait = RETRY.0;
    let mut before = false;
    while !stopped() {
        let began = Instant::now();
        if let Ok(mut socket) = open(client) {
            let missed = before || api::is_offline();
            // Also takes note that the server can be reached. If it cannot
            // be asked anything, the connection is of no use yet.
            if client.probe() {
                before = true;
                if let Err(error) = client.announce() {
                    eprintln!("ferrofin: cannot say what this app can do: {error}");
                }
                if news.send_blocking(News::Connected { missed }).is_err() {
                    return;
                }
                listen(&mut socket, &stopped, news);
            } else {
                let _ = socket.close(None);
                let _ = socket.flush();
            }
        }
        // One that held for a while may be tried again soon.
        if began.elapsed() >= STEADY {
            wait = RETRY.0;
        }
        let since = Instant::now();
        while since.elapsed() < wait && !stopped() {
            std::thread::sleep(NOTICE.min(wait));
        }
        wait = (wait * 2).min(RETRY.1);
    }
}

/// The address of the WebSocket of the server at `base`.
fn address(base: &str, device_id: &str) -> String {
    let base = match base.strip_prefix("https://") {
        Some(rest) => format!("wss://{rest}"),
        None => format!("ws://{}", base.trim_start_matches("http://")),
    };
    format!("{base}/socket?deviceId={device_id}")
}

fn open(client: &Client) -> Result<Socket> {
    let mut request = address(&client.base, client.device_id()).into_client_request()?;
    // As in every other request, which keeps the token out of the address.
    let headers = request.headers_mut();
    headers.insert("Authorization", client.auth_header().parse()?);

    let uri = request.uri();
    let host = uri.host().context("no host")?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let secure = uri.scheme_str() == Some("wss");
    let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
    let connect = |address| TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).ok();
    let mut addresses = (host, port).to_socket_addrs()?;
    let stream = addresses.find_map(connect).context("no connection")?;
    // Long enough for the greeting, which must not be cut in two.
    stream.set_read_timeout(Some(CONNECT_TIMEOUT))?;
    stream.set_write_timeout(Some(CONNECT_TIMEOUT))?;
    let (socket, _) =
        tungstenite::client_tls(request, stream).map_err(|error| anyhow!("{error}"))?;
    Ok(socket)
}

/// Passes on what the server says until the connection ends.
fn listen(socket: &mut Socket, stopped: &impl Fn() -> bool, news: &Sender<News>) {
    let mut every = KEEP_ALIVE;
    let (mut spoke, mut heard) = (Instant::now(), Instant::now());
    loop {
        if stopped() {
            let _ = socket.close(None);
            let _ = socket.flush();
            return;
        }
        if spoke.elapsed() >= every {
            let alive = json!({ "MessageType": "KeepAlive" }).to_string();
            if socket.send(Message::text(alive)).is_err() {
                return;
            }
            spoke = Instant::now();
        }
        // The server answers each of those, so this one is gone.
        if heard.elapsed() > every * 3 + NOTICE {
            return;
        }
        let message = match socket.read() {
            Ok(message) => message,
            // Nothing was said within the time a read may take.
            Err(Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue;
            }
            Err(_) => return,
        };
        heard = Instant::now();
        let Message::Text(text) = message else {
            continue;
        };
        match understand(&text) {
            Said::News(said) => {
                if news.send_blocking(said).is_err() {
                    return;
                }
            }
            Said::AliveWithin(limit) => every = (limit / 2).max(Duration::from_secs(1)),
            Said::Other => {}
        }
    }
}

fn understand(text: &str) -> Said {
    let Ok(message) = serde_json::from_str::<Value>(text) else {
        return Said::Other;
    };
    let data = &message["Data"];
    match message["MessageType"].as_str() {
        Some("ForceKeepAlive") => match data.as_u64() {
            Some(seconds) => Said::AliveWithin(Duration::from_secs(seconds)),
            None => Said::Other,
        },
        Some("UserDataChanged") => {
            let changes = Vec::<Change>::deserialize(&data["UserDataList"]);
            Said::News(News::Watched(changes.unwrap_or_default()))
        }
        Some("LibraryChanged") => Said::News(News::LibraryChanged),
        _ => Said::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn addresses_follow_that_of_the_server() {
        assert_eq!(
            address("http://10.0.0.2:8096", "d"),
            "ws://10.0.0.2:8096/socket?deviceId=d"
        );
        assert_eq!(
            address("https://films.example/jellyfin", "d"),
            "wss://films.example/jellyfin/socket?deviceId=d"
        );
    }

    #[test]
    fn understands_what_matters_here() {
        assert_eq!(
            understand(r#"{"MessageType":"ForceKeepAlive","Data":60}"#),
            Said::AliveWithin(Duration::from_secs(60))
        );
        let watched = understand(
            r#"{"MessageType":"UserDataChanged","Data":{"UserId":"u1","UserDataList":[
                {"ItemId":"m1","Key":"1","Played":true,"PlaybackPositionTicks":0,"PlayCount":2}]}}"#,
        );
        let Said::News(News::Watched(changes)) = watched else {
            panic!("{watched:?}");
        };
        assert_eq!(changes[0].item_id, "m1");
        assert!(changes[0].state.played && changes[0].state.play_count == 2);
        assert_eq!(
            understand(r#"{"MessageType":"LibraryChanged","Data":{"ItemsAdded":["a"]}}"#),
            Said::News(News::LibraryChanged)
        );
        assert_eq!(understand(r#"{"MessageType":"Play"}"#), Said::Other);
        assert_eq!(understand("nonsense"), Said::Other);
    }

    /// A server in the other end of a real connection.
    #[test]
    fn hears_the_server_and_says_that_it_is_alive() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let say = |text: &str| Message::text(text);
            let limit = say(r#"{"MessageType":"ForceKeepAlive","Data":1}"#);
            socket.send(limit).unwrap();
            // Wakes the other end, for which it is time then.
            std::thread::sleep(Duration::from_millis(1100));
            let changed = say(r#"{"MessageType":"LibraryChanged","Data":{}}"#);
            socket.send(changed).unwrap();
            socket.read().unwrap().into_text().unwrap().to_string()
        });
        let mut socket = open(&Client::new(&base, "token", "user", "device")).unwrap();
        let (sender, receiver) = async_channel::unbounded();
        listen(&mut socket, &|| false, &sender);
        assert_eq!(receiver.try_recv(), Ok(News::LibraryChanged));
        assert!(server.join().unwrap().contains("KeepAlive"));
    }

    /// Nobody there speaks TLS, which has to come out as an error.
    #[test]
    fn a_secure_connection_that_fails_is_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("https://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || drop(listener.accept()));
        assert!(open(&Client::new(&base, "token", "user", "device")).is_err());
        server.join().unwrap();
    }
}
