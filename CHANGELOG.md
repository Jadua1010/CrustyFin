# Changelog

All notable changes to CrustyFin are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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

[1.1.3]: https://github.com/denindavis01/CrustyFin/compare/v1.1.2...v1.1.3
[1.1.2]: https://github.com/denindavis01/CrustyFin/compare/v1.1.0...v1.1.2
[1.1.0]: https://github.com/denindavis01/CrustyFin/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/denindavis01/CrustyFin/compare/v0.9.0...v1.0.0
[0.9.0]: https://github.com/denindavis01/CrustyFin/compare/v0.2.1...v0.9.0
