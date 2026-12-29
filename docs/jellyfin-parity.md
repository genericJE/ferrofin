# Ferrofin and Jellyfin: what is missing, and a plan to add it

Written on 28 December 2026 against Ferrofin 0.3.1 (commit `674e429`) and Jellyfin 12.x.

## What was compared

Jellyfin is a server plus its clients. Ferrofin is a client, so the comparison is between Ferrofin and everything a Jellyfin user can do from the official clients: the web client (which also holds the admin dashboard), Jellyfin Desktop for the player settings a desktop app has, and the server API features those clients build on.

Left out: work the server does by itself with no client part (scanning, metadata fetching, transcoding as such). Where a server feature needs the client to ask for it or show it, it is in the list.

Ferrofin's side comes from reading the source. Jellyfin's side comes from what I know of the web client and API up to 10.11, plus the 12.0 release notes. I did not run a Jellyfin 12 server next to Ferrofin, so a few details of the newest web layout may differ.

## What Ferrofin has today

For reference, so the list below can be checked against it.

- Sign in with server address, user name and password; token in the system keychain; sign out; return to sign in when the token is rejected.
- Home: Continue watching (video only), Next up, Latest per library.
- Sidebar with every library. Movies, Shows and Music libraries list films, series and albums; any other library is browsed as folders.
- Sorting (name, added, released, rating, length) and filtering (status, lowest rating, decade, one genre, downloaded), both done on the loaded items.
- Pages for a film or episode (poster, year, length, age rating, community rating, overview), a show (season posters, episodes), a season, an album (tracks) and an artist (albums, reached from search only).
- Watched mark as a toggle, resume or play from start.
- Search while typing over films, series, episodes, albums, tracks and artists.
- Playback through mpv, always of the original file, drawn by the graphics card: pause, seek back 10 s and forward 30 s, seek bar, volume, full screen, previous and next, audio and subtitle menus with readable labels, a preferred audio language, subtitle styling with live preview, buffering notice.
- A bar for what is playing, with previous, pause, next, volume and stop.
- Progress reports to the server every 10 s and on stop.
- Downloads: queue with drag to reorder, pause, resume across restarts, several connections, optional transcode to a chosen resolution and bitrate, subtitles kept with the file, per season, show or album.
- Offline: the whole library's metadata and posters are copied locally, pages show saved data at once, watch state made offline is sent later.

Ferrofin is ahead of the web client in the last two points. Nothing in the plan should cost them.

## Missing features

Each has an id so that the plan can refer to it. "Today" says what Ferrofin does in its place, where that helps.

### A. Signing in, servers and accounts

| Id | Missing | Today |
|---|---|---|
| A1 | Quick Connect: sign in by showing a code that is approved on another device | Password only |
| A2 | Approving another device's Quick Connect code from the user settings | |
| A3 | Finding servers on the local network (UDP broadcast on port 7359) | Address is typed |
| A4 | Several servers remembered, with a list to pick from and switch between | One session |
| A5 | The server's public users on the sign in page, with pictures; switching user without typing the address again | |
| A6 | Forgot password (the PIN file flow) | |
| A7 | The server's login disclaimer and branding | |
| A8 | Changing the password; showing and uploading the profile picture | |
| A9 | Trying `https` and the usual ports for a bare host name; a warning for a server older than the client supports | `http://` is assumed |
| A10 | A device name the user can set, shown in the server's device list | The system's name ("macos") |

### B. Home

| Id | Missing | Today |
|---|---|---|
| B1 | Home sections the user picks and orders, stored on the server | Fixed three kinds |
| B2 | A row of the libraries with their pictures; hiding libraries from home and from Latest; the order of libraries | Sidebar, all of them |
| B3 | Continue listening and continue reading | Video only |
| B4 | Next up options: rewatching, the limit in days, episode or series pictures | |
| B5 | Live TV rows: on now, recordings | |
| B6 | Latest grouped the server's way, with a count on a series that got several episodes | Flat list |
| B7 | On cards: count of unwatched episodes, favourite mark, play on hover, a menu | Watched toggle only |
| B8 | Home and lists that update by themselves when the library or the watch state changes elsewhere | Refresh on opening |

### C. Browsing libraries

| Id | Missing | Today |
|---|---|---|
| C1 | Movies tabs: Suggestions, Favourites, Collections, Genres, Trailers | Films only |
| C2 | Shows tabs: Suggestions, Upcoming, Genres, Networks, Episodes | Series only |
| C3 | Music tabs: Album artists, Artists, Songs, Playlists, Genres, Suggestions | Albums only |
| C4 | More sort keys: critics' rating, age rating, play count, date played, date an episode was added, random | Five keys |
| C5 | More filters: favourites, several genres at once, exact years, tags, studios, age ratings, video type (4K, HD, SD, 3D), features (subtitles, trailer, extras, theme song), series status | Five filters |
| C6 | Letter picker to jump within a long list | |
| C7 | View choices: posters, thumbs, banners, list; titles and years on or off; films grouped into collections | Posters |
| C8 | Proper views for the other library kinds: collections, playlists, music videos, home videos and photos, books, mixed content | Plain folders |
| C9 | Play all and Shuffle for a whole library or folder | |
| C10 | Selecting several items for one action (mark watched, add to a playlist or collection, download, delete, refresh) | |
| C11 | Pages for a genre, a studio or network, a tag, a year, reached by clicking that on an item | |
| C12 | Missing and upcoming episodes in a season, when the user asks for them | |
| C13 | Server side sorting and filtering with paging, for libraries too large to load whole and for the keys in C4 and C5 that the loaded items do not carry | All on loaded items |

### D. Item pages

| Id | Missing | Today |
|---|---|---|
| D1 | Backdrop, logo and tagline | Poster only |
| D2 | Genres, studios, tags, directors and writers, each a link | |
| D3 | Cast and crew with pictures; a page per person with what they were in | |
| D4 | Links to IMDb, TMDb and the like; critics' rating; premiere date; "ends at"; a show's status and air time | |
| D5 | Media info: the file's video, audio and subtitle streams, container, size, bitrate, path | |
| D6 | Picking a version where an item has several; picking audio and subtitle track before playing | |
| D7 | Chapters as a row of scenes with pictures | |
| D8 | Extras (special features), local trailers, remote trailers, theme songs and theme videos | |
| D9 | More like this; the collections an item is in | |
| D10 | Favourite toggle | |
| D11 | Item menu: play next, add to queue, add to playlist, add to collection, shuffle, instant mix, copy stream address, play on another device | Play, download, watched |
| D12 | Show page: a Play button that goes on with the next up episode; cast; a Next up row | Play starts at the first episode |
| D13 | Season page: overviews in the episode list; specials placed where they aired | |
| D14 | Album page: discs set apart; link to the artist; more from this artist | |
| D15 | Artist page: reachable from Music; biography; songs; albums the artist appears on; similar artists | From search, albums only |
| D16 | Collection page (grouped by kind) and playlist page (ordered, with total length) | Plain folders |

### E. Video playback

| Id | Missing | Today |
|---|---|---|
| E1 | Asking the server how to play (PlaybackInfo with a device profile): transcoding or remuxing when the original cannot be played or the line is too slow, HLS, a play session id, truthful reports of play method and chosen streams | `stream?static=true`, reported as direct play |
| E2 | A quality menu in the player and bitrate limits in settings (home and away), with the line's speed measured | |
| E3 | Choosing the version at play time (goes with D6) | |
| E4 | Subtitle files that lie next to the video on the server, or that the server downloaded, while streaming | Only with downloads |
| E5 | Subtitle preferences: language, mode (default, smart, only forced, always, none); "play default audio track"; remembering the choice per show; all of it stored on the server | Audio language, stored locally |
| E6 | Playback speed | |
| E7 | Subtitle timing offset, audio offset, subtitle position, a second subtitle track | |
| E8 | Chapters in the player: marks on the seek bar, a list, next and previous chapter | |
| E9 | Trickplay: preview pictures while hovering over or dragging the seek bar | |
| E10 | Media segments: a Skip button for intro, credits, recap, preview and adverts, and settings to skip each kind by itself | |
| E11 | Next episode card near the end with a countdown; the auto play setting; "Are you still watching?" | Plays on silently |
| E12 | Cinema mode: the server's intros and trailers before a film | |
| E13 | Aspect modes (fit, fill, stretch), zoom, deinterlacing | Fit |
| E14 | Playback info overlay: codecs, bitrates, dropped frames, play method, buffer | |
| E15 | A small video that keeps playing while browsing | Leaving the video stops it |
| E16 | More keys and mouse: mute, seek by percent with digits, frame step, chapter keys, speed keys, double click for full screen, wheel for volume, lengths of the skip steps as settings | Ten keys |
| E17 | Repeat and shuffle for a video queue, and a panel showing the queue | |
| E18 | Player settings as in Jellyfin Desktop: audio device, channel layout, passthrough, exclusive mode, hardware decoding on or off, HDR tone mapping, matching the display's refresh rate, own mpv options | Fixed |
| E19 | Casting to Chromecast and AirPlay receivers | |
| E20 | Resume rules read from the server (lowest and highest percent, shortest length) | 90 % and 10 s, fixed |
| E21 | Keeping the display awake during playback | Not done, as far as the source shows |
| E22 | Videos in several parts played as one; disc images and disc folders | |

### F. Music

| Id | Missing | Today |
|---|---|---|
| F1 | The queue as a list: reorder, remove, clear, save as playlist; play next and add to queue | Hidden queue |
| F2 | Shuffle and repeat (one, all) | |
| F3 | Instant mix from a song, album, artist or genre | |
| F4 | Lyrics, plain and timed, following the song | |
| F5 | Gapless playback of an album; volume levelling from the server's gain values (track or album) | Track by track |
| F6 | A full "now playing" page with large art | Bar only |
| F7 | The system's media controls: media keys, Now Playing on macOS, MPRIS on Linux, SMTC on Windows | |
| F8 | Audiobooks: resume, speed, chapters | |
| F9 | Music videos | |
| F10 | Audio transcoding for a slow line (the universal audio endpoint) | Original always |

### G. Favourites, playlists and collections

| Id | Missing |
|---|---|
| G1 | Favourites: mark anything, a Favourites page across kinds |
| G2 | Playlists: create, rename, delete, add and remove, reorder, play, shuffle |
| G3 | Shared playlists: public or private, other users who may edit |
| G4 | Collections: create, add and remove items, delete |

### H. Search

| Id | Missing | Today |
|---|---|---|
| H1 | More kinds: people, playlists, collections, books, music videos, videos, photos, channels and programmes | Six kinds |
| H2 | Suggestions while the field is empty | |
| H3 | Results past the first hundred | Limit of 100 |

### I. Live TV and recording

All of it is missing.

| Id | Missing |
|---|---|
| I1 | Channel list with logos, favourite channels |
| I2 | Programme guide as a grid over time, with day picker and filters |
| I3 | Programmes on now and coming up, by kind (films, sport, children, news) |
| I4 | Watching a channel: opening and closing a live stream, transcoding |
| I5 | Recording a programme or a series; timers and their settings; schedule |
| I6 | Recordings library |

### J. Other media

| Id | Missing |
|---|---|
| J1 | Photos: viewer, zoom, slide show |
| J2 | Books: EPUB reader with reading progress |
| J3 | PDF reader |
| J4 | Comics (CBZ, CBR) reader |
| J5 | Channels provided by plugins |

### K. Sessions: remote control and watching together

| Id | Missing |
|---|---|
| K1 | A WebSocket connection to the server, with keep alive, and the client's capabilities announced |
| K2 | Being controlled: play this, pause, seek, volume, next, tracks, show a message |
| K3 | Controlling others: the list of sessions, "play on", a remote control page |
| K4 | SyncPlay: create and join groups, play, pause and seek together, shared queue, waiting for buffering members, time sync |
| K5 | Server notices: restarting, shutting down, a scan running |

### L. Personal settings

| Id | Missing | Today |
|---|---|---|
| L1 | Settings kept on the server so they follow the user: the user configuration and the display preferences | Local database |
| L2 | Display: date and time format, backdrops on or off, theme songs and videos on or off, show missing episodes, items per page | |
| L3 | Home: the sections of B1 and B2 | |
| L4 | Playback: the settings of E2, E5, E10, E11, E12 and E16, highest number of audio channels | Audio language, volume |
| L5 | Interface language; Jellyfin is translated into about a hundred | English |
| L6 | Themes (light, dark and others) | One dark theme |

### M. Editing the library (for users allowed to)

| Id | Missing |
|---|---|
| M1 | Edit metadata: titles, overview, dates, genres, tags, people, studios, ratings, external ids, locked fields |
| M2 | Edit images: pick from providers, upload, delete, order backdrops |
| M3 | Identify an item by searching the providers; refresh metadata, with its modes |
| M4 | Subtitles: search the providers, download to the server, upload, delete |
| M5 | Lyrics: search, upload, delete |
| M6 | Delete media from the server |
| M7 | Merge and split versions |

### N. Administration

All of it is missing; the web client's dashboard does this today.

| Id | Missing |
|---|---|
| N1 | Overview: server info, active sessions with what they play, activity log, restart, shut down, scan all |
| N2 | General settings, branding |
| N3 | Users: create, delete, library access, permissions, parental controls (ratings, tags, schedules), passwords |
| N4 | Libraries: add, remove, paths, and each library's options |
| N5 | Playback: transcoding, resume, streaming limits, trickplay |
| N6 | Devices and API keys |
| N7 | Live TV: tuners, guide providers, channel mapping, recording settings |
| N8 | Networking |
| N9 | Plugins: catalogue, installed, repositories, each plugin's own settings page |
| N10 | Scheduled tasks with triggers; logs; backups |
| N11 | The first run wizard of a new server |

### O. The app as a whole

| Id | Missing | Today |
|---|---|---|
| O1 | Using the whole app from the keyboard: arrow keys through grids, visible focus | Mouse, plus a few shortcuts |
| O2 | A layout for a television: large type, gamepad and remote | |
| O3 | Screen reader support | |
| O4 | A link to an item that can be copied and opened | |
| O5 | Sending the client's log to the server | |

## Development plan

### How it is ordered

By what depends on what, and within that by how much a user gains per piece of work. Each numbered step is meant to be one commit with one idea, and where a step replaces old code it removes it in the same commit. Steps that change nothing a user sees come first in their phase. Tests go with the step they test; a phase ends with the documentation.

Sizes are relative: S is up to a day, M a few days, L a week or more, XL several weeks.

Phases 1 to 4 build on phase 0. From phase 5 on the phases are mostly independent of each other and can be reordered to taste; the order given is by reach.

### What comes first

Decided on 28 December 2026: phases 0, 1, 2, 4, 5 and 7, in that order. Phases 3, 6 and 8 to 12 wait. Casting to Chromecast and AirPlay (12.4) is wanted in the end, but is not a priority.

What that means for steps that lean on a phase that waits:

- 0.8, the WebSocket connection, is in: it already brings watch marks and
  new items from the server. Being controlled from other devices is phase 6
  and waits.
- Phase 0 is finished. Each piece went in with something that uses it, except
  the long text field, which waits for the metadata editor.
- 4.2 leaves out saving the queue as a playlist, which needs the queue page of 3.1.
- 4.5 leaves out "play next" and "add to queue", which come with 3.1 as well.

### Phase 0: groundwork

Nothing here adds a feature by itself, and most of it should change nothing visible.

| Step | Work | Size | Needed by |
|---|---|---|---|
| 0.1 | Done. Split `src/ui.rs` (5,200 lines) into a module per page plus one for the shared widgets, without changing behaviour. Some fifteen new pages are coming | M | everything |
| 0.2 | Done. Move every string the user sees into one table behind a lookup function, English only. Doing this before the new pages is far cheaper than after | M | L5 |
| 0.3 | Done. Colours behind a theme struct in place of constants | S | L6 |
| 0.4 | Done. Widen `api::Item` with the fields the server already offers: people, studios, tags, taglines, provider ids, media sources, chapters, trickplay, favourite flag, play count, unplayed count, critic rating, status. All optional, so saved items still load | S | C, D, E |
| 0.5 | Done. Shared widgets that gpui does not bring: a menu that opens at the pointer, a dialog, tabs, a toast, a multi line text field | M | most pages |
| 0.6 | Done. A query builder for `/Items` (sort, filters, paging) next to the current whole library load, and a page type that loads as it scrolls. Offline keeps using the saved copy | M | C4, C5, C13 |
| 0.7 | Done. PlaybackInfo: a device profile built from what mpv plays, a `MediaSource` type, the play session id, and reports that carry it. Playback still picks direct play, so nothing changes yet | M | E1 to E4, I4 |
| 0.8 | Done. A WebSocket connection with keep alive and reconnect, announcing the client's capabilities, delivering typed messages to the app. Needs one new crate (tungstenite fits the blocking style of `api.rs`) | M | B8, K |
| 0.9 | Done. Read and write the user configuration and the display preferences, with the local database as the offline copy | S | L1 |

### Phase 1: item pages and browsing

Read only work against the API, and the most visible gain.

| Step | Work | Covers | Size |
|---|---|---|---|
| 1.1 | Done. Backdrop, logo, tagline on item pages | D1 | S |
| 1.2 | Done. Genres, studios, tags, directors, writers as links to a filtered grid | D2, C11 | M |
| 1.3 | Done. Cast and crew row; person page | D3 | M |
| 1.4 | Done. External links, critics' rating, premiere date, "ends at", show status | D4 | S |
| 1.5 | Done. Media info dialog | D5 | S |
| 1.6 | Done. Chapters row (plays from that point) | D7 | S |
| 1.7 | Done. More like this; collections the item is in | D9 | S |
| 1.8 | Done. Extras and local trailers as rows; remote trailers opened in the browser | D8 (first part) | S |
| 1.9 | Done. Show page: Play continues with next up; Next up row; cast | D12 | S |
| 1.10 | Done. Season page: overviews, specials in place, missing and upcoming episodes behind a setting | D13, C12 | M |
| 1.11 | Done. Album page: discs, artist link, more from the artist | D14 | S |
| 1.12 | Done. Artist page in full; Album artists and Artists tabs in Music | D15, C3 (part) | M |
| 1.13 | Tabs in Movies, Shows and Music: Suggestions, Genres, Collections, Trailers, Upcoming, Networks, Episodes, Songs | C1, C2, C3 | L |
| 1.14 | Server side sort keys and filters, with the current ones kept for offline | C4, C5, C13 | M |
| 1.15 | Letter picker | C6 | S |
| 1.16 | View choices per library, remembered | C7 | M |
| 1.17 | Collection and playlist pages; views for music videos, home videos, mixed libraries | D16, C8 (without photos and books) | M |
| 1.18 | Card extras: unwatched count, play on hover | B7 (part) | S |
| 1.19 | Play all and Shuffle on libraries and folders | C9 | S |
| 1.20 | Search: more kinds, suggestions, paging | H1 (without live TV), H2, H3 | S |
| 1.21 | Home: Continue listening, grouped Latest, library row | B3 (audio), B6, B2 (row) | S |

### Phase 2: the player

| Step | Work | Covers | Size |
|---|---|---|---|
| 2.1 | Done, except under Linux. Keep the display awake while a video plays | E21 | S |
| 2.2 | Done. Load the server's external subtitle files when streaming | E4 | S |
| 2.3 | Done. Version picker on the item page and in the player; audio and subtitle pickers before playing | D6, E3 | M |
| 2.4 | Done. Subtitle language and mode, default audio track, remembered per show, stored on the server; the local audio language setting moves over | E5 | M |
| 2.5 | Done. Transcoding and remuxing through PlaybackInfo when direct play fails or a limit is set; reports say what really happens | E1 | L |
| 2.6 | Done, but for the speed test. Quality menu, bitrate limits for home and away, speed test | E2 | M |
| 2.7 | Done. Playback speed | E6 | S |
| 2.8 | Done, but for the second subtitle track. Subtitle and audio offset, subtitle position, second subtitle track | E7 | S |
| 2.9 | Done; the chapters are stepped through, not listed. Chapter marks, chapter list, chapter keys | E8 | S |
| 2.10 | Done; without them only the time is shown. Trickplay previews on the seek bar; chapter pictures as fallback | E9 | M |
| 2.11 | Done. Media segments: Skip button, and auto skip per kind | E10 | M |
| 2.12 | Done. Next episode card, auto play setting, "still watching?" | E11 | M |
| 2.13 | Done, but for the mouse wheel. Keys and mouse of E16, with skip lengths as settings | E16 | S |
| 2.14 | Done. Aspect modes, zoom, deinterlacing | E13 | S |
| 2.15 | Done. Playback info overlay | E14 | S |
| 2.16 | Queue panel, repeat and shuffle for video | E17 | S |
| 2.17 | Small video while browsing | E15 | M |
| 2.18 | Resume rules from the server | E20 | S |
| 2.19 | Player settings page: audio device, channels, passthrough, exclusive mode, hardware decoding, tone mapping, refresh rate, own mpv options | E18 | M |
| 2.20 | Cinema mode | E12 | S |
| 2.21 | Videos in several parts; disc images through the server's remux | E22 | S |

### Phase 3: music

| Step | Work | Covers | Size |
|---|---|---|---|
| 3.1 | Queue page: reorder, remove, clear; play next and add to queue in item menus | F1, D11 (part) | M |
| 3.2 | Shuffle and repeat | F2 | S |
| 3.3 | Gapless playback (hand mpv the next track ahead of time) | F5 (part) | M |
| 3.4 | Volume levelling from the server's gain values | F5 (rest) | S |
| 3.5 | Now playing page | F6 | S |
| 3.6 | Lyrics, timed ones following the song | F4 | M |
| 3.7 | Instant mix | F3 | S |
| 3.8 | System media controls, one step per system: macOS, then MPRIS, then Windows | F7 | L |
| 3.9 | Audiobooks: resume, speed, chapters | F8, B3 (rest of audio) | S |
| 3.10 | Audio transcoding under a bitrate limit | F10 | S |
| 3.11 | Music videos in artist and album pages | F9 | S |

### Phase 4: favourites, playlists, collections

| Step | Work | Covers | Size |
|---|---|---|---|
| 4.1 | Favourite toggle on pages and cards, queued offline like the watched mark; Favourites page and tabs; favourites filter | G1, D10, B7 (rest), C1 (Favourites) | M |
| 4.2 | Playlists: create, add, remove, reorder, rename, delete; save the queue as one | G2, F1 (save) | M |
| 4.3 | Shared playlists | G3 | S |
| 4.4 | Collections: create, add, remove, delete | G4 | S |
| 4.5 | The rest of the item menu: add to playlist, add to collection, copy stream address, copy link | D11 (rest), O4 | S |
| 4.6 | Selecting several items, with the actions that exist by then | C10 | M |

### Phase 5: signing in and accounts

Independent of phases 1 to 4; Quick Connect in particular is small and could be done at any time.

| Step | Work | Covers | Size |
|---|---|---|---|
| 5.1 | Try `https` and the usual ports; warn about an old server | A9 | S |
| 5.2 | Quick Connect sign in | A1 | S |
| 5.3 | Server discovery on the local network | A3 | S |
| 5.4 | Sessions keyed by server and user in the database and the keychain, with today's single session migrated. Nothing visible yet | A4, A5 (groundwork) | M |
| 5.5 | Server list and user list on the sign in page; switching; saved library and downloads kept per server | A4, A5 | M |
| 5.6 | Login disclaimer; forgot password | A7, A6 | S |
| 5.7 | Profile page: picture, password, approve a Quick Connect code, device name | A8, A2, A10 | S |

### Phase 6: live sessions

Builds on step 0.8.

| Step | Work | Covers | Size |
|---|---|---|---|
| 6.1 | Apply watch state and library changes as the server announces them | B8 | M |
| 6.2 | Server notices | K1 (visible part), K5 | S |
| 6.3 | Being controlled | K2 | M |
| 6.4 | Session list, "play on", remote control page | K3, D11 (play on) | M |
| 6.5 | SyncPlay: time sync and group membership first, then play, pause and seek, then the shared queue, then buffering | K4 | XL |

### Phase 7: settings, languages, themes

| Step | Work | Covers | Size |
|---|---|---|---|
| 7.1 | Move the settings that Jellyfin keeps on the server to the server | L1, L4 | M |
| 7.2 | Display settings | L2 | S |
| 7.3 | Home sections editor; hidden libraries; library order; Next up options | L3, B1, B2 (rest), B4 | M |
| 7.4 | Themes | L6 | S |
| 7.5 | Interface languages: a loader for Jellyfin web's translation files where the strings match, and the language setting | L5 | L |

### Phase 8: live TV and recording

| Step | Work | Covers | Size |
|---|---|---|---|
| 8.1 | Channels page; watching a channel through a live stream | I1, I4 | L |
| 8.2 | Programmes on now and coming up; live TV rows on home; live TV in search | I3, B5, H1 (rest) | M |
| 8.3 | Guide grid | I2 | L |
| 8.4 | Recording, timers, schedule | I5 | M |
| 8.5 | Recordings library | I6 | S |

### Phase 9: other media

| Step | Work | Covers | Size |
|---|---|---|---|
| 9.1 | Photo viewer and slide show; photo libraries | J1, C8 (photos) | M |
| 9.2 | Comics reader (archives of pictures, so close to the photo viewer) | J4 | M |
| 9.3 | EPUB reader with progress; Continue reading; book libraries | J2, B3 (books), C8 (books) | XL |
| 9.4 | PDF reader | J3 | L |
| 9.5 | Plugin channels | J5 | S |
| 9.6 | Theme songs and theme videos on item pages | D8 (rest) | S |

### Phase 10: editing the library

Shown only to users whose policy allows it.

| Step | Work | Covers | Size |
|---|---|---|---|
| 10.1 | Refresh metadata; delete media, with a confirmation | M3 (refresh), M6 | S |
| 10.2 | Subtitles: search, download, upload, delete | M4 | M |
| 10.3 | Lyrics: search, upload, delete | M5 | S |
| 10.4 | Identify | M3 (rest) | M |
| 10.5 | Metadata editor | M1 | L |
| 10.6 | Image editor | M2 | M |
| 10.7 | Merge and split versions | M7 | S |

### Phase 11: administration

| Step | Work | Covers | Size |
|---|---|---|---|
| 11.1 | Overview with sessions and activity; restart, shut down, scan | N1 | M |
| 11.2 | Users and their policies | N3 | L |
| 11.3 | Libraries and their options | N4 | L |
| 11.4 | General, branding, playback, networking | N2, N5, N8 | L |
| 11.5 | Devices, API keys, scheduled tasks, logs, backups | N6, N10 | M |
| 11.6 | Live TV setup | N7 | M |
| 11.7 | Plugins: catalogue, install, remove, repositories; each plugin's settings opened in the browser | N9 | M |
| 11.8 | First run wizard | N11 | M |
| 11.9 | Client log upload | O5 | S |

### Phase 12: reach

| Step | Work | Covers | Size |
|---|---|---|---|
| 12.1 | Keyboard navigation everywhere, with visible focus | O1 | L |
| 12.2 | Television layout and gamepad | O2 | L |
| 12.3 | Screen reader support | O3 | L or blocked |
| 12.4 | Casting | E19 | XL |

## Decisions to make before or along the way

1. **Administration (phase 11).** Plugin settings pages are HTML that the server hands out, so a native client cannot show them without embedding a web view. I would build the dashboard natively only as far as it is used often (overview, users, libraries, tasks) and open the browser for the rest. Doing all of it natively is the largest block of work in the plan for the least use.
2. **Casting (12.4).** Decided: wanted, later. mpv cannot send to a Chromecast or AirPlay receiver; both need their own protocol code and, for Chromecast, the server transcoding to what the receiver takes.
3. **Screen readers (12.3).** Depends on what gpui exposes to the system's accessibility API. Check that first; if it exposes nothing, this is blocked upstream.
4. **Books (9.3, 9.4).** EPUB and PDF each need a rendering engine, which gpui is not. Either large new dependencies or handing the file to the system's reader, which loses reading progress.
5. **Remote trailers (1.8).** They are YouTube links and mpv's `ytdl` is switched off on purpose. The plan opens them in the browser; playing them inside the app would need yt-dlp installed.
6. **Translations (7.5).** Reusing Jellyfin web's translation files gives a hundred languages at once but ties Ferrofin's wording to theirs. The other way is own files with few languages.
7. **Splitting `ui.rs` (0.1).** Not a feature, but I would not start the new pages without it.
