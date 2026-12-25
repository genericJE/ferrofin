# Handoff: lighter playback on Windows and Linux

A prompt for a new session on a Windows or Linux machine. Paste everything
below the line. It is one prompt for both; the session works out which
platform it is on.

---

You are working in the ferrofin repo (a Jellyfin desktop client in Rust on gpui, playing video
through libmpv). Pull master first. The goal: make video playback lighter on THIS machine
(Windows or Linux) the way it was already done on macOS, without any loss of picture quality.

## What already happened (on macOS, all on master)

- b9fcba4 The player is event driven: mpv's wakeup and render-update callbacks wake the tick
  loop (src/mpv.rs `Signal`, `woken`; src/player.rs `tick`). No more 5 ms polling.
- db95a38 `cache=auto` instead of `yes`, so downloaded files are not read ahead into memory.
- 503438e mpv's built-in Lua scripts are not loaded.
- 26975b7 macOS only: mpv renders with OpenGL into a CAOpenGLLayer on an NSView, which gpui's
  `NativeView` shows beneath the controls (src/gpu_video.rs, cfg `gpu_video` set in build.rs).
  CPU went from 64% to about 20% of a core at 1080p and from 114% to about 21% at 4K (M1).
  The renderer is freed and recreated when nothing plays, to give its textures back.
- 8970069 A "Buffering…" indicator on the video screen (`Player::buffering`).

The first three and the indicator are cross-platform but were never run on Windows or Linux.
Windows and Linux still use the software path: mpv's SW render API fills a BGRA buffer per
frame (`Mpv::render_frame`), which gpui paints as an image.

## What the macOS profiling showed, which likely holds here too

- On the software path nearly all CPU is mpv converting each frame to RGB on the CPU (zimg),
  plus a texture upload per frame in gpui. Decoding is cheap by comparison.
- A cheaper converter (`sws-allow-zimg=no`, `sws-fast=yes`, bilinear) cut CPU by more than
  half but was REJECTED: it changes the picture slightly and does not convert HDR or wide
  gamut colours at all. Do not bring it back. No setting that lowers quality is acceptable.
- So the only real win is keeping frames on the GPU.

## What is known about the GPU route on these platforms

- At the pinned gpui revision (Cargo.toml, zed rev a95b361), `NativeView::new` fails on every
  platform but macOS, and the `surface` primitive is a no-op in both the DirectX renderer
  (gpui_windows) and the wgpu renderer (gpui_wgpu). The gpui source is in
  ~/.cargo/git/checkouts/zed-*/. Check whether that is still true, and whether a newer gpui
  revision adds native views or surfaces for this platform.
- mpv's render API offers only OpenGL and software. `wid` embedding (mpv drawing into a
  window handle with its own GPU renderer) did not work on macOS; it is documented for
  Windows (HWND) and X11 but not Wayland, and an embedded child window would sit on top of
  gpui's content, so the controls, OSD and track menus could not draw over it.
- Nothing else was checked on Windows or Linux. Treat the above as leads, not facts.

## What to do, in this order

1. Verify first, change nothing: build, run the tests and Clippy on both feature sets
   (`--no-default-features` too), and confirm playback, pause, seek, subtitles and the
   buffering indicator work here with the commits above.
2. Measure a baseline on the software path: CPU and memory for a 1080p and a 4K clip,
   playing and paused. On macOS this used a temporary, never committed hook in `AppView::new`
   that plays a local file given in an env var (`Track { item, stream: path }` with no
   client), plus ffmpeg test clips (`testsrc2` with noise, and a still image encoded as
   BT.709 for pixel comparisons). Profile to confirm where the time goes on this machine.
3. Investigate whether mpv can render on the GPU inside gpui on this platform, with gpui
   still drawing the controls over the video. Probe outside the repo with small standalone
   programs before touching project code. Report what works, what does not and the risks,
   then stop and ask before implementing.
4. If a route is approved: keep the software path as the fallback (as
   `FERROFIN_SOFTWARE_VIDEO=1` does on macOS), compare output against the software path
   frame for frame, check colour management, and check memory while playing and after
   playback ends.

## Things that went wrong on macOS, to check here

- The GPU layer was not colour managed at first, so colours came out oversaturated on a
  wide gamut display until it was tagged sRGB.
- mpv kept about 240 MB of textures after a 4K clip ended, until the renderer was replaced.
- mpv asks to be drawn before it has a frame; do not treat that as "has a picture".
- The pointer over a native view does not reach gpui elements behind it; a transparent
  element in front with `.occlude()` was needed to bring the controls back on mouse move.

## How I work

- Commit directly on master, no feature branches unless I ask. One idea per commit, each
  one building and passing Clippy on its own. No Co-Authored-By lines.
- Ask before committing and before pushing. Do not push unless I say so.
- Report numbers before and after, say plainly what you did not test, and never trade
  picture quality for speed.
- Do not enter passwords. If a real Jellyfin stream needs testing and the app is signed
  out, ask me to sign in.
