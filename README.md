# JellyAmp

A Winamp-flavoured desktop music player for [Jellyfin](https://jellyfin.org), written in pure
Rust on [Rune](https://github.com/anomalyco/rune). No Electron, no web wrapper: it talks to your
Jellyfin server directly and streams audio over your network.

> JellyAmp is an independent project. It is not affiliated with or endorsed by Jellyfin or Winamp.

![JellyAmp library view](docs/screenshot.png)

## Features

- **Albums and songs** browser with cover art fetched from your server
- **Winamp-style transport**: play/pause, previous/next, seek, volume, and progress readout
- **Play random**: pull a random track from your whole library
- **Direct play** with an automatic server-side MP3 transcode fallback for codecs your machine
  can't decode
- **Keyboard shortcuts**: `space` play/pause, `←`/`→` seek 5s, `n` next, `p` previous, `m` mute
- **One-click disconnect**; the access token is removed from disk
- Native builds for macOS, Linux, and Windows

## Install

Download the latest build for your platform from the
[Releases](https://github.com/abrudtkuhl/jellyamp/releases) page.

- **macOS** — open the `.dmg`, drag **JellyAmp** into Applications. Release builds are ad-hoc
  signed for now, so the first launch may need right-click → **Open** (or
  `xattr -dr com.apple.quarantine /Applications/JellyAmp.app`). Signed and notarized builds will
  replace these once the project has a Developer ID.
- **Linux** — unpack the `.tar.gz` and run `./install.sh --prefix ~/.local`, or copy the
  `jellyamp` binary anywhere on your `PATH`. You need a working Vulkan or OpenGL driver and the
  usual desktop libraries (`libxkbcommon`, Wayland or X11).
- **Windows** — unzip and run `JellyAmp.exe`. Windows SmartScreen may warn about an unsigned
  executable; choose **More info → Run anyway**.

## Connect

On first launch, enter:

- **Server address** — e.g. `http://your-server:8096` or `https://music.example.com`. A bare
  `host:port` gets `http://`; a pasted Jellyfin web URL (`/web/#/music`) is trimmed to the API
  root.
- **Username** and **password** — your normal Jellyfin account. Leave the password empty if your
  server has no password.

JellyAmp signs in with `POST /Users/AuthenticateByName` and remembers the session. HTTPS uses
your operating system's certificate store, so private CAs installed on the machine work.

## Privacy and local data

JellyAmp talks only to the Jellyfin server you enter. It has no analytics, telemetry, or
third-party services.

Tracks stream progressively: playback starts once a small buffer has arrived, the rest is fetched
in memory in the background, and nothing is written to disk. Temporary files from older versions
are cleared on launch.

The session (server URL, username, and access token) is stored in:

| Platform | Location |
| --- | --- |
| macOS | `~/Library/Application Support/JellyAmp/session.json` |
| Linux | `~/.local/share/JellyAmp/session.json` |
| Windows | `%APPDATA%\JellyAmp\session.json` |

On Unix the file is written with `0600` permissions. Use **DISCONNECT** in the footer to delete it
and return to the sign-in screen.

## Build from source

Prerequisites: [Rust](https://rustup.rs) (stable, edition 2024) and `git` (the Rune dependency is
pinned to a Git revision).

```bash
cargo build --release
./target/release/jellyamp
```

The first build compiles Rune and its GPU stack, so it takes a while. After that, rebuilds are
fast.

On Debian/Ubuntu, install the Linux windowing and audio headers first:

```bash
sudo apt-get install libxkbcommon-dev libwayland-dev libasound2-dev pkg-config
```

### Tests and checks

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Packaging

Each platform has a script that produces an artifact under `dist/`:

```bash
./scripts/package-macos.sh          # JellyAmp-<version>.dmg (macOS only)
./scripts/package-linux.sh          # jellyamp-<version>-linux-<arch>.tar.gz
pwsh ./scripts/package-windows.ps1  # JellyAmp-<version>-windows-x86_64.zip
```

The macOS script signs ad-hoc by default. For a release build, set a Developer ID identity and a
keychain profile created with `xcrun notarytool store-credentials`:

```bash
MACOS_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
NOTARY_PROFILE="jellyamp-notary" \
./scripts/package-macos.sh
```

The script then signs the app, notarizes it, staples the ticket, and builds the DMG. The release
workflow does the same when the matching repository secrets are configured.

## Layout

- `src/api.rs` — Jellyfin REST client and session persistence (blocking; runs on Rune's pool)
- `src/audio.rs` — progressive streaming + rodio playback (cpal output, Symphonia decoding)
- `src/app.rs` — state, `setup`/`poll`, actions; background work through `rune::Latest`
- `src/view.rs` — the skin
- `src/main.rs` — `AppSpec`
- `assets/` — app icon source and generated platform icons
- `packaging/` — desktop metadata and bundling templates
- `scripts/` — release packaging scripts

## License

[MIT](LICENSE)
