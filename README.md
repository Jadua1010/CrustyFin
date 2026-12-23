<p align="center">
  <img src="assets/logo.svg" alt="Jadua Media" width="96" />
</p>

# Jadua Media Client

A lightweight, fast native Jellyfin desktop client built in Rust, configured for Jadua Studios' Jellyfin and Seerr services.

<img src="docs/screenshots/home-spotlight.png" alt="Jadua Media Home Spotlight (Grove Dark)" width="1600" />

## Philosophy

Most desktop media clients either wrap a heavy browser engine that wastes memory or lock you into an inflexible player with little control over playback. Jadua Media is built around three core principles:

- **Lightweight & Fast**: Pure native desktop performance with GPU-accelerated rendering and zero webview overhead, keeping startup instant and memory usage lean even across massive Jellyfin libraries.
- **Controller-Friendly**: Clean spatial layouts, high-contrast focus targets, and big-screen-friendly ergonomics designed to feel effortless whether you are at a desk or leaning back with a keyboard, remote, or controller.
- **Your Player, Your Progress**: Intended for people who want real control over what plays their media—without giving up Jellyfin library sync and progression tracking. Enjoy a seamless inbuilt player with full watch-state and resume tracking, or launch media in your preferred external player of choice.

## Core Features

- **Inbuilt Player & External Player Choice**
  - **Inbuilt Player**: Stream directly inside Jadua Media with hardware decoding (up to 4K `D3D11` on Windows; software `libmpv` up to 1080p on macOS/Linux), HDR tone mapping, a subtle pause showcase overlay, buffered cache progress and **seek-bar trickplay previews** (Jellyfin 10.9+), **Skip Intro / Credits / Recap** (manual or automatic with per-show rules and Undo), **Up Next** auto-play countdown, an interactive Episodes drawer, external subtitle loading (`.srt`, `.ass`, `.ssa`, `.vtt`, `.sup`), customizable subtitle appearance (positioned cleanly above the seek bar while controls show), a stream & file technical info inspector, display/system wake locks, and automatic Jellyfin progress and resume syncing.
  - **External Player Support**: Switch anytime between **MPV**, **VLC**, **MPC-HC**, **PotPlayer**, **IINA**, **Celluloid**, **SMPlayer**, **QuickTime**, or a **custom player executable**, with live playback progress and completion syncing (`MPV` IPC, `VLC` HTTP, `MPC-HC` web UI, `PotPlayer` `WM_USER`, and Linux `MPRIS2`) plus managed MPV installation and updates right inside Settings.
- **Jellyfin Remote Play**: Cast video and music from the Jellyfin mobile app or another client to Jadua Media, then remotely pause, seek, stop, and adjust volume; source, audio-track, and start-position selections are honored.
- **Live TV**: Dedicated **Live TV** channel grid with channel numbers, logos, `LIVE` badges, current programme metadata and progress bars, automatic guide refresh, and direct/HLS channel tuning with proper Jellyfin tuner release on stop.
- **Picture-in-Picture Mode**: Pop video out from the inbuilt player (`P` or the player HUD button) into a floating mini window while browsing the rest of your library or working across other apps. Drag it from anywhere but its buttons and scrub bar. It opens where you last left it, at the size you left it. On Windows and macOS it keeps the video's shape as you resize it, and its pin button (or **Settings → Audio & Subtitles**) chooses whether it stays on top; on top on macOS, it follows you across Spaces and sits alongside fullscreen windows. Drags and edge-resizes on Linux/GNOME, includes hover playback controls (play/pause, ±10s skip, mute, scrub bar with cache progress, elapsed/total duration), continuous Jellyfin resume tracking, and one-click return via **Expand** or **Resume Full Player** in the top navigation bar.
- **Smart Playback & Track Intelligence**: Configurable hardware video decoding (`NVDEC`, `D3D11VA`, `Vulkan`, `VideoToolbox`, or `Auto Safe`), tunable demuxer RAM cache sizes (`512` / `1024` / `2048 MB`), optional audio passthrough, and automatic language/track ranking for audio and subtitles.
- **Seerr Discover & Requests**: Sign in through Seerr with your Jellyfin account to browse movies and series, see recommendations, search the full catalog (including titles not yet in Jellyfin), and submit requests.
- **Unified Library, Multi-Server Failover & Quick Connect**: Link one saved profile per Jellyfin server into a **Unified Library** that combines tabs (same name, or every movie library in one tab and every show library in another) and merges matching titles across servers with selectable **Video Versions** or only the **best quality** copy, per-profile **Watched / Favorite** sync switches, dual LAN (`HTTP`) and remote (`HTTPS`) endpoint probing with automatic failover, passwordless **Quick Connect** sign-in, a **Profiles & Servers** management view, and global Quick Search (`Ctrl+K` / `Cmd+K`).
- **Theming Engine & Ambient Personalization**: Supports **System**, **Light**, and **Dark** appearance modes, six curated presets (**Jadua Media**, **Slate**, **Ocean**, **Grove**, **Ember**, **Obsidian**), custom hex theme cloning and editing, tunable contrast and glass opacity sliders, selectable interface fonts (**Outfit**, **System Sans**, **JetBrains Mono**), **Font Size Scaling** (`100%`–`140%`), and optional adaptive ambient page gradients sampled from each title's backdrop or album cover.
- **Customizable Home & Responsive Catalogs**: Full-bleed hero spotlight blending into Continue Watching and Next Up (with **Remove** + Undo directly on cards), independent **Home hero** and **Details backdrop** height sliders, a **Home card size** slider (`50%`–`130%`), optional **Info on hover** for Home's cards (synopsis, and the languages: original, dub, subtitles or multi-language), customizable Home section ordering and visibility per profile, background poster prefetching, virtualized card grids for smooth scrolling on massive libraries, and flexible display scaling (`Auto`, `90%`–`130%`).
- **Movies, TV Shows, YouTube & Playlists**: Responsive catalog grids with instant search, sorting dropdowns, genre filtering, hover actions, Season/Episode drilldowns, and a dedicated 16:9 YouTube Archive view.
- **English & French**: Menus, buttons and messages in English or Français (**Settings → Home & Interface**), switched without a restart.
- **Credits & Filmographies**: Details pages name the director, writers and cinematographer, with a **Cast** row of actors below. Click any of them for their page: photo, birth date, biography, and every movie and show they are in or worked on, across every server of the Unified Library.
- **Dedicated Music Library**: Multi-tab Music browser supporting Albums, Suggestions, Album Artists, Artists, Playlists, Songs, Genres, and Collections with a persistent cross-app mini-player.
- **Native Window Polish**: App-drawn title bar and resize borders on GNOME (Wayland), optional **Hide title bar while watching** setting on Windows, and full `Cmd+Q` / app menu quit handling on macOS.
- **Metadata & Artwork Management**: Edit media metadata, run Jellyfin remote **Identify** lookups, and browse/apply high-resolution remote artwork directly inside the app.
- **Built-in Engine & App Updates**: Check for, install, or update the managed MPV playback engine and app releases (including AppImage updates when running from an AppImage) straight from **Settings → MPV Engine & Hardware**.

## Screenshots

### Ambient Details, Inbuilt Playback & Music Mini-Player

<table>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/title-details.png" alt="Title Details with Ambient Backdrop Inheritance" width="1600" />
      <br />
      <sub><strong>Ambient Details Page</strong> — backdrop-derived gradient, clearlogo, version &amp; track preferences</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/inbuilt-player.png" alt="Inbuilt libmpv Player with Seek Cache and Picture-in-Picture Controls" width="1600" />
      <br />
      <sub><strong>Inbuilt Player</strong> — hardware decoding, cache seek preview, subtitles, audio/speed &amp; Picture-in-Picture HUD</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center">
      <img src="docs/screenshots/music-player.png" alt="Music Album View and Persistent Cross-App Mini-Player" width="1600" />
      <br />
      <sub><strong>Music Album &amp; Persistent Mini-Player</strong> — album-derived ambient background, full tracklist &amp; docked playback controls</sub>
    </td>
  </tr>
</table>

### Theming Engine (`Settings → Home & Interface`)

Customize appearance mode (**System**, **Light**, **Dark**), switch between six built-in palettes, clone or create custom hex color themes live, and fine-tune contrast, glass opacity, backdrop color inheritance, and interface typography.

<table>
  <tr>
    <td colspan="2" align="center">
      <img src="docs/screenshots/theming-presets.png" alt="Settings Color Scheme and Built-in Theme Presets" width="1600" />
      <br />
      <sub><strong>Color Schemes &amp; Built-in Presets</strong> — System, Light &amp; Dark modes paired with Jadua Media, Slate, Ocean, Grove, Ember &amp; Obsidian</sub>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/theming-custom-editor.png" alt="Custom Hex Theme Creator in Settings" width="1600" />
      <br />
      <sub><strong>Custom Theme Creator</strong> — customize accent colors, surface tints &amp; hex values with live preview</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/theming-controls.png" alt="Contrast, Glass Opacity, Ambient Backdrop Toggle &amp; Interface Fonts" width="1600" />
      <br />
      <sub><strong>Fine-Grained Controls</strong> — Contrast, Glass opacity, Backdrop inheritance toggle &amp; Outfit / System Sans / JetBrains Mono fonts</sub>
    </td>
  </tr>
</table>

### Theme Showcase

<table>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/home-spotlight.png" alt="Grove Dark Theme on Home Spotlight" width="1600" />
      <br />
      <sub><strong>Grove (Dark)</strong> — Home Spotlight &amp; Continue Watching</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/theme-ember.png" alt="Ember Dark Theme on TV Shows" width="1600" />
      <br />
      <sub><strong>Ember (Dark)</strong> — Shows catalog &amp; Next Up</sub>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/theme-obsidian.png" alt="Obsidian Dark Theme on Music Library" width="1600" />
      <br />
      <sub><strong>Obsidian (Dark)</strong> — Dedicated Music Albums library</sub>
    </td>
  </tr>
</table>

## Upcoming Features

- **Deeper Controller & External Tracking Support**: Full end-to-end gamepad navigation across every view and expanded progression tracking workflows across external player sessions.

## Keyboard Shortcuts

### App Navigation

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+K` / `Cmd+K` | Quick Search |
| `Ctrl+,` / `Cmd+,` | Open Settings |
| `F5` or `Ctrl+R` / `Cmd+R` | Refresh Active View |
| `Alt+Left` / `Backspace` / Mouse Back, or `Cmd+[` / `Option+Left` *(macOS)* | Navigate Back |
| `Alt+Right` / Mouse Forward, or `Cmd+]` / `Option+Right` *(macOS)* | Navigate Forward |
| `F11`, or `Ctrl+Cmd+F` *(macOS)* | Toggle Fullscreen |
| `Esc` | Close Dialog (Settings, Search, …) / Menu / Details |
| `Cmd+Q` | Quit Jadua Media *(macOS)* |

### Inbuilt Player

| Shortcut | Action |
| :--- | :--- |
| `Space` / `K` | Play / Pause |
| `J` / `L` or `Left` / `Right` | Back / Forward 10s (`Shift` for 30s) |
| `Up` / `Down` | Volume Up / Down |
| Scroll over the video (mouse wheel or two fingers) | Volume Up / Down |
| `M` | Mute / Unmute |
| `V` | Subtitles On / Off |
| `0`–`9` | Jump to 0%–90% of the Video |
| `,` / `.` | Step One Frame Back / Forward (Pauses) |
| `<` / `>` (`Shift+,` / `Shift+.`) | Slower / Faster (0.75×–2×) |
| `E` | Toggle Episodes Drawer |
| `C` | Toggle Subtitles Menu |
| `I` | Toggle Stream & File Technical Info |
| `S` | Skip Active Intro / Credits / Recap |
| `N` | Play Next Episode |
| `P` | Enter Picture-in-Picture |
| `F` / `F11` | Toggle Fullscreen |
| `Esc` | Close Menu / Exit Fullscreen / Close Player |

The playback keys work without bringing up the player's controls; moving the pointer brings them back.

In picture-in-picture, the playback keys (`Space`/`K`, `J`/`L`, the arrows, `M`, `V`, `0`–`9`, `,` `.` `<` `>`) work the same, scrolling over it changes the volume, and `F` or `Esc` returns to the full player.

### Media Keys and System Media Controls

The app shows what's playing in the player, picture-in-picture or the music player, with its title, artwork and position, in the system's media controls:

- **Windows**: the media panel in the volume flyout and on the lock screen.
- **macOS**: Now Playing in Control Center and on the lock screen, AirPods and other headphones.
- **Linux**: GNOME's and KDE Plasma's media controls, through MPRIS. `playerctl` works too.

The play/pause, next and previous keys on keyboards and headsets control it, as do remotes such as KDE Connect on a phone. Next plays the next episode or track; Previous goes back to the start (for music, to the track before when near the start already); Stop closes the player or picture-in-picture, or stops the music. Dragging the position seeks. On Linux, the volume can be set from the media controls too, and clicking the app entry there brings its window to the front.

## Development Setup

### Prerequisites

- [Rust](https://rustup.rs/) (stable toolchain)
- **macOS builds**: **Xcode** installed (required for native macOS builds)
- **Linux builds**: `pkg-config`, `libssl-dev`, `libasound2-dev`, `libclang-dev`, `libfontconfig-dev`, `libfreetype-dev`, `libvulkan-dev`, `libwayland-dev`, `libx11-dev`, `libx11-xcb-dev`, `libxcb1-dev`, `libxcb-render0-dev`, `libxcb-shape0-dev`, `libxcb-xfixes0-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`
- **Playback Engine**:
  - **Windows / macOS**: Inbuilt `libmpv` and external MPV CLI can be installed and updated directly from **Settings → MPV Engine & Hardware**, or via a system [MPV](https://mpv.io/) install (`C:\Program Files\MPV Player\mpv.exe` on Windows, `brew install mpv`, MacPorts' `sudo port install mpv` or `/Applications/mpv.app` on macOS). mpv's own macOS builds need macOS 15 or later, so on macOS 12–14 Settings can't install the external MPV; install it with MacPorts instead.
  - **Windows installer and portable zip** include `libmpv` (mpv's official LGPL build), so music and the inbuilt player work straight away. The portable executable does not; install the engine from Settings.
  - **macOS releases** include `libmpv` (mpv 0.36, from [media-kit/libmpv-darwin-build](https://github.com/media-kit/libmpv-darwin-build), LGPL), so music and the inbuilt player work without Homebrew. When Homebrew's `mpv` is installed, Jadua Media uses its newer `libmpv` instead. The external MPV player bundled with them needs macOS 15 or later; on macOS 12–14, Jadua Media uses an mpv you install yourself instead, for example with MacPorts (`sudo port install mpv`).
  - **Linux**: Requires `glibc 2.39+` (Ubuntu 24.04+, Debian 13+, Fedora 40+, Arch/CachyOS) and system `mpv` / `libmpv2` (e.g., `sudo apt install mpv libmpv2` on Debian/Ubuntu, `sudo dnf install mpv mpv-libs` on Fedora, `sudo pacman -S mpv` on Arch/CachyOS).
    - Download either `JaduaMediaClient-x86_64.AppImage` (`chmod +x JaduaMediaClient-x86_64.AppImage && ./JaduaMediaClient-x86_64.AppImage`) or `JaduaMediaClient-linux-x86_64.tar.gz`, which includes `./install.sh` (`./install.sh --uninstall` to remove) to register the binary, icon, and `.desktop` entry for app menus and docks.
    - **WSLg note**: Under WSL2/WSLg, unset `WAYLAND_DISPLAY` (`env -u WAYLAND_DISPLAY ./JaduaMediaClient`) so GPUI uses XWayland instead of WSLg Weston's `xdg_wm_base` v1.

### Run Tests & Development Build

```bash
cargo test
cargo run
```

### Build Production Binary

#### Windows (`x86_64`)

```bash
cargo build --release
```

The compiled binary is written to `target/release/crustyfin.exe`.

#### Linux (`x86_64`)

```bash
cargo build --release
```

The compiled binary is written to `target/release/crustyfin`.

#### macOS (Apple Silicon / Intel / Universal)

```bash
# Native host architecture
cargo build --release

# Or build a Universal Binary (Apple Silicon + Intel)
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin
lipo -create \
  target/aarch64-apple-darwin/release/crustyfin \
  target/x86_64-apple-darwin/release/crustyfin \
  -output crustyfin
```

The native release binary is written to `target/release/crustyfin`.

> **macOS Gatekeeper Note:** macOS `.app` builds from CI are ad-hoc signed, not notarized, so macOS blocks the first launch. On macOS 15 and later, try to open the app once, then choose **Open Anyway** in **System Settings → Privacy & Security**. On macOS 12–14, use **Right-Click → Open**. Or clear the quarantine flag first with `xattr -cr /Applications/JaduaMediaClient.app`.

### Automated CI & Releases

[`.github/workflows/release.yml`](.github/workflows/release.yml) runs Linux tests on pushes to `main`. Version tags build all platforms and publish a GitHub Release; manual **workflow_dispatch** runs build all platforms without publishing:
- **Windows (`x86_64`)**: `JaduaMediaClient-Setup.exe` installs per-user under `%LOCALAPPDATA%\JaduaMedia`, alongside its app data, with Start menu and desktop shortcuts and an uninstaller. `JaduaMediaClient-windows-x86_64_portable.zip` *(with bundled MPV and `libmpv`)* and `JaduaMediaClient_portable.exe` are the portable alternatives.
- **macOS (`arm64` & `x86_64`)**: `JaduaMediaClient-macos-arm64.dmg` / `.app.zip` and `JaduaMediaClient-macos-x64.dmg` / `.app.zip` *(each with bundled `mpv.app` and `libmpv`)*
- **Linux (`x86_64`)**: `JaduaMediaClient-x86_64.AppImage` and `JaduaMediaClient-linux-x86_64.tar.gz` *(both require system `mpv` / `libmpv2` and `glibc 2.39+`; the tarball includes `install.sh` for `.desktop` and dock integration)*

Pushing a version tag (e.g. `git tag v0.10.0 && git push origin v0.10.0`) automatically publishes a GitHub Release with all Windows, macOS, and Linux downloads attached.

## App Data Location

- **Windows**: `%LOCALAPPDATA%\JaduaMedia` (also contains the installed application files)
- **macOS**: `~/Library/Application Support/CrustyFin`
- **Linux / Unix**: `$XDG_DATA_HOME/CrustyFin` (or `~/.local/share/CrustyFin`)

## Contributing & Bug Reports

Jadua Media is under active development, with ongoing work focused on playback reliability, discovery and controller ergonomics.

Contributions, bug reports, UX feedback, and feature ideas are welcome:
- **Found a bug or rough edge?** Open an issue on GitHub with your OS, player mode (`Inbuilt` or external), and steps to reproduce.
- **Want to contribute?** Fork the repository, create a branch from `main`, verify with `cargo test`, and submit a pull request.

## License

Licensed under the [MIT License](LICENSE).
