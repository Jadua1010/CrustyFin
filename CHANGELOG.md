# Changelog

All notable changes to CrustyFin are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed
- **Escape** closes a details page or music drill-down but no longer moves between top-level tabs. Mouse Back/Forward, `Alt+Left` / `Alt+Right` and `Backspace` still walk the full history.
- Removed the **View Series** pill from episode details pages; the clickable show name and the **Go to Series** context-menu action remain.
- The inbuilt player's software renderer (always used on macOS and Linux) renders at up to 1080p again and hands each frame over without copying it. The Windows GPU path still renders at up to 4K.
- Going Back to **Live TV** refreshes the guide when it is more than a minute old.
- External players: VLC's HTTP password now comes from the OS random number generator, VLC / MPC-HC polling uses `reqwest` (no proxy, short timeouts), and Linux MPRIS polling reuses one D-Bus connection per playback.

### Fixed
- The inbuilt player and Picture-in-Picture no longer redraw 20 times a second while paused, buffering or opening a stream.
- The archive, music and episode search boxes follow **Font Size Scaling** immediately instead of after a restart.

### Removed
- Unused custom-player branches for `.app` bundles and bare command names (Settings only accepts executable files).

## [1.1.5] - 2026-12-15

### Fixed
- **Home Next Up Thumbnail Cards**:
  - Updated the Home **Next Up** carousel to render 16:9 landscape thumbnail cards matching **Continue Watching** (preferring episode/backdrop landscape artwork over series poster crops and displaying `Series • SxxExx` metadata).
  - Suppressed progress bar and remaining-time overlays on unstarted cards with `0` playback position.

## [1.1.4] - 2026-12-15

### Added
- **External Player Progress & Completion Sync**:
  - **VLC** (Windows, macOS, Linux): Launches via `--extraintf=http` with an ephemeral loopback port (`127.0.0.1`) and per-launch HTTP Basic Auth password, handles VLC's `stopped` state after playback without overwriting saved progress to `0`, and detects near-end completion.
  - **IINA** (macOS) & **Celluloid** (Linux): Uses `iina-cli --keep-running --mpv-input-ipc-server` and `--mpv-input-ipc-server` (with Linux MPRIS2 fallback).
  - **SMPlayer / Linux MPRIS2**: Monitors `org.mpris.MediaPlayer2.Player` over session D-Bus (`zbus`) matched by child PID.
  - **MPC-HC** & **PotPlayer** (Windows): Polls MPC-HC `/variables.html` (detecting `EnableWebServer` / `WebServerPort` from portable `.ini` or registry) and PotPlayer windows via `WM_USER` `SendMessageTimeoutW`.
  - Routes custom external player binaries by executable name with `ApiKey` query preservation for non-mpv players.
- **Independent Height & Typography Controls** (**Settings → Homepage Layout**):
  - Added two independent height sliders (**Home hero height** and **Details backdrop height**, `45%–100%`) with live preview, reset buttons, and responsive compact scrim/foreground spacing.
  - Added **FONT SIZE SCALING** (`Default 100%`, `Medium 112%`, `Large 125%`, `Extra Large 140%`) scaling typography across views, details, player HUD, and modals without enlarging card grids, navigation height, or layout padding.
- **Navigation & Sort Improvements**:
  - Unified Back/Forward history stack supporting **mouse Back/Forward side buttons**, `Alt+Left` / `Alt+Right`, `Backspace`, TopNav Back, player close/PiP expand on Back, and multi-hop drilldowns (`Episode → Series`).
  - Added explicit **View Series** pill on episode details pages, resting link underline/chevron on series headers, and a **Go to Series** context-menu action on episodes.
  - Replaced click-to-cycle catalog sort buttons on Movies, Shows, and Custom collections with dropdown menus displaying all sort modes.

### Fixed
- **Inbuilt Player Sharpness & Frame Pacing**:
  - Lifted render target clamp from `1920x1080` to `3840x2160` (4K), enabled high-quality `vo=libmpv` scalers (`spline36` / `mitchell`, `dither-depth=auto`, `rgba16f` D3D11 intermediate FBO, SW `lanczos`), removed `BLOCK_FOR_TARGET_TIME` readback stalls and per-frame buffer zero-fills, switched active video redraws to VSync-locked `window.request_animation_frame()`, gated stream stat polling on Info (`I`) panel visibility, and snapped contain bounds to 1:1 physical device pixels across DPI scales.
- **Picture-in-Picture Bottom-Right Placement**:
  - Captures the main window's active display and places PiP cleanly at the bottom-right work area across monitors, DPI scales, Windows DWM invisible borders (`rcWork` + `DWMWA_EXTENDED_FRAME_BOUNDS`), macOS `visibleFrame` + floating level, and Linux (`WindowKind::Normal` to avoid WM dialog centering).

## [1.1.3] - 2026-12-13

### Added
- **Live TV Support**:
  - Added a dedicated **Live TV** view (`catalog_live_tv.rs`) with channel grid cards displaying channel numbers, logos (with text fallback), `LIVE` badges, current programme titles/episodes/time ranges, and live progress bars; refreshes guide data automatically after 60 seconds.
  - Added channel tuning via `/Items/{id}/PlaybackInfo?autoOpenLiveStream=true` with direct stream or server HLS transcode fallback, and included `LiveStreamId` and `PlaySessionId` in playback reports so Jellyfin releases the tuner when playback stops.
- **Skip Intro, Credits & Media Segments**:
  - Fetches skippable segments (`/MediaSegments/{itemId}`) from Jellyfin 10.10+ and plugins such as Intro Skipper (skipped for Live TV).
  - Shows a contextual **Skip Intro / Skip Credits / Skip Recap / Skip Preview / Skip Ad** button (`S` shortcut) inside the inbuilt player.
  - Added **Intros** settings under **Settings → Audio & Subtitles** (**Ask to Skip** / **Skip Automatically**), an **Undo** prompt after automatic intro skips, and an in-player **"Skip intros automatically?"** per-show prompt with per-show overrides editable or removable in Settings.
- **Up Next & Auto-Play Next Episode**:
  - Added an **Up Next** card inside the inbuilt player appearing at the start of end credits (or 25 seconds before the end when no credits segment exists), with a 15-second countdown, **Play now**, and **Cancel / Hide** actions.
  - Added a **Next** button in player controls and an `N` shortcut to advance immediately, rolling cleanly into the next season and skipping missing/unplayable episodes while preserving the chosen media version (e.g., 4K vs. 1080p).
  - Added **Next Episode** setting (**Play Automatically** / **Stop After Episode**) under **Settings → Audio & Subtitles**.
- **External Subtitles**:
  - Added loading of external subtitle files (`.srt`, `.ass`, `.ssa`, `.vtt`, `.sup`) in both the inbuilt player (`sub-add` using authenticated headers) and external `mpv` (`--sub-files-append` + `--sid`).
- **Episode Version Picker & Show Navigation**:
  - Added an **N VERSIONS** badge on multi-version episode cards and a **PLAY VERSION** section in the context menu for any multi-version item.
  - Made the show name clickable on episode details pages to open the show directly on that episode's season.
- **Screen Wake Lock**:
  - Added cross-platform playback wake locks (`wake_lock.rs`) to keep the display awake during inbuilt video playback and keep the system awake during inbuilt audio playback (`SetThreadExecutionState` on Windows, `IOPMAssertionCreateWithName` on macOS, XDG Desktop Portal `Inhibit` / `org.freedesktop.ScreenSaver` via `zbus` on Linux), releasing automatically when paused, stopped, or closed.
- **Crash Diagnostics**:
  - `crash.log` panic reports now capture stack backtraces (`std::backtrace::Backtrace::force_capture()`) with secrets redacted.

### Changed
- **Remote Artwork Picker (`Edit Images → Search Online Art`)**:
  - Sorts results by resolution (largest first) with a **Resolution / Votes** toggle (ties fall back to votes, score, then size; Fanart likes count as votes).
  - Displays each image's rating score and vote/like count.
  - Fetches all remote image results rather than capping at 40, paginating 60 at a time with **Show more**, uses thumbnail URLs for grid previews while applying full-resolution originals, matches preview frames to each artwork type without cropping standard poster cards, drops trailing `•` when language is absent, and displays `Size unknown` instead of `0×0`.

### Fixed
- **External Link Click Crash on Windows**: Moved `ShellExecuteW` onto a background thread in `open_external_url` to prevent re-entrant GPUI `RefCell already borrowed` panics when clicking links such as **GitHub Releases ↗**.
- **Embedded Track Numbering with External Subtitles**: Excluded external tracks when calculating embedded `mpv` audio and subtitle track IDs so external subtitles listed first by Jellyfin no longer shift embedded track selection.
- **Untagged Subtitle Selection in "Always On" Mode**: When subtitle mode is set to **Always On** and no track matches the preferred language, falls back to selecting a non-forced subtitle without a language tag.

## [1.1.2] - 2026-12-09

### Security
- Self-updater fails closed without a `SHA256SUMS.txt` entry, restricts downloads to trusted HTTPS GitHub release hosts, and caps download size.
- Moved Jellyfin access tokens out of image and stream URLs into `Authorization` headers (fixing 401 errors on Jellyfin 10.11+/12 `mpv` streams).
- Staged, PE-validated, and atomically swapped `libmpv` and `mpv` updates; disabled `ytdl`, scripts, and config in inbuilt `libmpv`.
- Hardened the release workflow with read-only default token permissions, SHA-pinned actions, and SHA-256-verified bundled `mpv` (`v0.42.0`).

### Fixed & Improved
- Paginated library queries instead of hard-capping results, added a panic hook, poison-tolerant SQLite access with in-memory cache fallback, connectivity monitoring with an offline badge, and automatic reload of failed images/pages once reconnected.
- Added ellipsis truncation, plain-text rendering of HTML/BBCode overviews, readable error messages, hidden admin-only actions for non-admin users, two-click sign-out, opaque music queue, stable Settings height, and caret placement fixes.

## [1.1.0] - 2026-12-06

### Added
- Theming engine with **System**, **Light**, and **Dark** modes, six built-in presets, custom hex theme editor, contrast/glass sliders, selectable interface fonts, and ambient backdrop color inheritance.
- Inbuilt music mini-player and updated brand logo assets.

## [1.0.0] - 2026-12-04

### Added
- Security hardening, dynamic hardware decoding (`hwdec`), public GitHub release updater, and cross-platform CI builds (Windows, macOS arm64/x64, Linux).

## [0.9.0] - 2026-12-01

### Added
- Inbuilt `libmpv` player, redesigned series layout, Picture-in-Picture mode, and UI polish.

[Unreleased]: https://github.com/denindavis01/CrustyFin/compare/v1.1.5...HEAD
[1.1.5]: https://github.com/denindavis01/CrustyFin/compare/v1.1.4...v1.1.5
[1.1.4]: https://github.com/denindavis01/CrustyFin/compare/v1.1.3...v1.1.4
[1.1.3]: https://github.com/denindavis01/CrustyFin/compare/v1.1.2...v1.1.3
[1.1.2]: https://github.com/denindavis01/CrustyFin/compare/v1.1.0...v1.1.2
[1.1.0]: https://github.com/denindavis01/CrustyFin/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/denindavis01/CrustyFin/compare/v0.9.0...v1.0.0
[0.9.0]: https://github.com/denindavis01/CrustyFin/compare/v0.2.1...v0.9.0
