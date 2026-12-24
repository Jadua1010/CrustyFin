# Changelog

All notable changes to CrustyFin are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
### Changes

## [1.2.0] - 2027-01-24
### Changes
- Added startup sound
- Added music in while browsing the menus, why, because why not, it is a media player after all
- Added syncplay support, allowing users to watch media in sync with friends or family over the internet
- Added encrypted offline downloads for movies, episodes, and full seasons, with progress/cancel controls, in-memory playback, right-side Downloads navigation, and no API timeout on media streams. Transfers temporarily stage plaintext, which is encrypted and removed before completion.
- Failed downloads can be removed manually and are automatically cleaned up on restart.
- Fixed local controls and episode changes not syncing across SyncPlay devices
- Queue new films with the party before switching local playback, and report queue or clock-sync failures
- Start remote film changes even when Jellyfin reports a queue-only reason or equal update timestamp
- A few extra bug fixes and improvements here and there, including some performance optimisations

## [1.1.1] - 2027-01-23
### Changes
- Fixed dates in the changelog whoops
- Also improved integration with SEERR, fixed some issues here and there
- Implemented requesting of series through SEERR
- Added better filters with searching through SEERR, including filtering by genre, year, and more
- Also improved GitHub Actions workflow to release app more efficiently in relation to current MacOS runner issues

## [1.1.0] - 2027-01-23
### Changes
- Added remote control support for mobile devices, allowing users to control playback and navigate the media library from their smartphones or tablets.
- Fixed slight dimming of playback video compared to other players, ensuring consistent brightness and color accuracy across all platforms.
- Improved SEERR integration with enhanced search capabilities and better handling of media metadata, providing a more seamless experience when discovering new content.

## [1.0.1] - 2026-12-23
### Changes
- Fixed a few Jadua Media Server integration issues.
- Updated theming so it matches website branding colours

## [1.0.0] - 2026-12-23
- First release of the Jadua Media Player, born from crustyfin, changelogs below are from the crustyfin project. From this point on, changelogs will be in the Jadua Media Player repository.

### Changes
- Added Seerr integration for media management and discovery.
- Performance optimisations and bug fixes for a smoother user experience.
- Updated branding and UI elements to reflect the new Jadua Media Player identity.

## [0.9.7] - 2026-12-22

### Added
- **Media controls on macOS and Linux**: what plays in the player, picture-in-picture or the music player now shows in the system's media controls, with its title, artwork and position, as it already did on Windows. On macOS, that is Now Playing in Control Center and on the lock screen; the media keys and AirPods control it. On Linux, CrustyFin speaks MPRIS, so GNOME's and KDE Plasma's media controls, the media keys, KDE Connect and `playerctl` work with it. There, the volume can be set from the media controls too, and clicking CrustyFin brings its window to the front. CrustyFin leaves the controls when nothing plays.
- **Credits on details pages**: under the synopsis, "Directed by", "Written by" and "Cinematography" name the crew, when the server lists them. Producers and casting directors are left out. The row of cards at the bottom, now called **Cast**, shows only the actors and guest stars; someone who plays two parts has one card with both. Jellyfin's usual metadata (TMDb) brings directors and writers but not cinematographers, so that line only shows where a library has them.
- **A page for each person**: click a director's or writer's name, or an actor's card, to see their photo, birth date and place, and biography, then every movie and show they are in or worked on, newest first. With the Unified Library it lists titles from every server, one card per title. Other servers are searched by the person's name. Back and `Esc` return to where you were.
- **Home card size**: a slider in **Settings → Home & Interface**, under **Hero height & card size**, makes the cards in Home's rows smaller, down to 50%, to fit more on screen, or larger, up to 130%. Library tabs keep their own size.
- **Info on hover**: an optional switch in **Settings → Home & Interface**, under **Home cards**, off unless turned on. Rest the pointer on a card in a Home row for about half a second and a panel opens beside it with the synopsis, year, length, rating and quality, and the languages: the audio and subtitle languages it has, and a label such as "Original language", "Original language, French subtitles" (in your subtitle language), "English dub" or "Multi-language". Jellyfin doesn't store a title's original language, so it is told from the title's countries and original title, as the player does to pick an audio track; with neither, the languages are listed without a label. A whole show has no languages to list, only its episodes do. The panel goes on whichever side has room and stays inside the window.
- **Unified Library: combine libraries by kind**: a new choice in **Settings → Audio & Subtitles**, under **Unified Library · Library tabs**. **Same Kind Together** puts every movie library, on every server, in one **Movies** tab and every show library in one **Shows** tab, whatever they are called, so "Films" on one server and "4K Movies" on another are one library. **Same Name Together**, the default, keeps the old way: only libraries of the same kind and name share a tab. Other kinds of library, such as music, still go by name.
- **Unified Library: best quality only**: a new choice under **Unified Library · Copies of a title**. A title on several servers, or in several libraries, was already one card offering every copy as a version. **Best Quality Only** offers only its best copy: the highest resolution, then the highest bitrate when every copy reports one. Copies of the same quality all stay, so another server can play the title when one is offline, and a title in Continue Watching keeps the copy it was being watched on. Watched and favorite changes still reach every copy. **Every Version** is the default.
- **French**: **Settings → Home & Interface → Interface language** switches menus, buttons and messages between English and Français, at once and without a restart. Titles, synopses and names still come from your server as they are. In French, the language label in **Info on hover** uses the usual short forms: **VF** for a French dub, **VOSTFR** for the original language with French subtitles, **VO** and **Multi**; times read in 24 hours ("Fin à 21:40") and lengths as "1 h 30 min". Some technical messages, such as connection errors, stay in English.

### Fixed
- **Next Up on the Shows tab can be hidden**: Next Up's switch in **Settings → Home & Interface** only hid the Home row, so Next Up still showed above the shows on the Shows tab. That row now has its own switch under **Shows tab**.

## [0.9.6] - 2026-12-21

### Added
- **The Mac's own shortcuts**: `Cmd+[` and `Cmd+]` go back and forward, as in Finder and Safari, and `Ctrl+Cmd+F` toggles fullscreen (`F11` usually shows the desktop on a Mac). In text boxes, `Cmd+Left` and `Cmd+Right` go to the start and end, with `Shift` to select, as a Mac keyboard has no Home or End. The existing keys still work.

### Changed
- **Player keys leave the controls hidden**: `F`, `Space`, `J`/`K`/`L` and the other playback keys, and media keys, now do their job without bringing up the player's controls, including while paused from the keyboard. Before, every key brought them up for a few seconds. Moving the pointer or clicking still brings them up. Going fullscreen no longer brings them up either, as the window reported a pointer move while it changed size. Seeks with `J`, `L`, the arrows or `0`–`9` now show a short message instead, such as "+10 s" or "1:00 / 2:30". This applies in picture-in-picture too.

### Fixed
- **The search box shows ⌘K on macOS**, not Ctrl+K.
- **The player's controls stay hidden while the mouse is still**: they no longer come back every few seconds during playback. Windows can tell a window the mouse moved when other windows on screen change, though it didn't, and the player took each of those as a real move. Now only a move of more than a few pixels brings the controls back, so a mouse's jitter doesn't either. ([#1](https://github.com/denindavis01/CrustyFin/issues/1))
- **Subtitles turn on and off without rebuffering**: `V` and the subtitles menu's "Off" now hide the subtitles instead of switching the track off. Switching a track on makes the player read the stream again for it, which paused the video to buffer. A video that starts with subtitles off has a track ready but hidden, so the first time you turn them on is instant too. Choosing a different track still has to read the stream again.
- **Stop in Windows' media controls**: the Stop button, such as KDE Connect's on a phone, now ends playback as the player's own close button does. The player or picture-in-picture closes, or the music stops. Before, it did nothing. ([#13](https://github.com/denindavis01/CrustyFin/issues/13))

## [0.9.5] - 2026-12-21

### Added
- **Keep picture-in-picture on top, or not**: a pin button at the top of the picture-in-picture window, and **Settings → Audio & Subtitles → Picture-in-Picture**, choose whether it stays above other windows. The choice is remembered. Windows and macOS; on Linux the desktop decides, and most offer "Always on Top" in the window menu (Alt+Space).
- **More player keys**: `J` and `L` skip back and forward 10 seconds like the arrow keys (`Shift` for 30), `V` turns subtitles off and back on (to the track you had, else your preferred language), `0`–`9` jump to that tenth of the video, `,` and `.` step one frame back or forward, and `<` and `>` slow down or speed up (0.75× to 2×). A short message over the picture says what changed, such as "Volume 40%", "Subtitles off" or "Speed 1.25×". All of them work in picture-in-picture too, where `F` or `Esc` returns to the full player.
- **Scroll to change the volume** anywhere over the video, in the full player and in picture-in-picture, with a mouse wheel (5% a notch) or a two-finger touchpad scroll. It works while the controls are hidden, and a short message says the new volume. Sideways scrolls are left alone. ([#12](https://github.com/denindavis01/CrustyFin/issues/12))
- **Windows media controls**: CrustyFin now shows up in Windows' media controls with the title, artwork and position of what is playing, in the player, picture-in-picture or the music player. Play/pause, next and previous keys on keyboards and headsets work, as do the media panel in the volume flyout and on the lock screen, and remotes such as KDE Connect on a phone. Next plays the next episode or track. Previous goes back to the start, and for music to the track before when near the start already. Dragging the position seeks. ([#13](https://github.com/denindavis01/CrustyFin/issues/13))
- **Picture-in-picture opens where you left it**, at the size you left it, even after restarting CrustyFin. The size carries over to a video of another shape as about the same area. If that screen is gone or has shrunk, it opens on screen anyway. On Linux with Wayland the desktop places windows, so there only the size comes back.

### Changed
- **Move picture-in-picture by dragging anywhere on it** but its buttons and scrub bar, not only along its top edge. A click on the picture still plays or pauses, and a double-click returns to the full player without leaving it paused or playing.
- **Picture-in-picture keeps the video's shape** when it opens and while you resize it from any edge or corner, so a widescreen film or a 4:3 show fills it without black bars. Windows and macOS. On Windows, snapping it to a side of the screen keeps the shape too, and it can no longer be maximized (its return button goes to the full player). It never grows bigger than its screen, and a video much taller or wider than usual gets black bars inside a window that fits instead. When the video's shape changes during playback, the window keeps its corner of the screen and stays on screen, without taking focus from another app.

### Fixed
- **Double-clicking CrustyFin's own title bar** (GNOME on Wayland) maximizes or restores the window wherever you click on the bar. Before, it only worked on the left side. A press now becomes a window move only once the pointer has moved a few pixels, so a slight movement during a double-click no longer turns it into a drag. ([#5](https://github.com/denindavis01/CrustyFin/issues/5))
- **Esc closes dialogs**: Settings, search and the other dialogs now close with Esc, as their X does. Something open inside one goes first: a click-again confirmation, the image URL box, the theme creator, or a sign-in step, which goes back a step. In Edit Metadata, Esc while typing in a field leaves the field first, so a stray press doesn't throw away your edits. First-time setup, and the profile picker when no one is signed in, have no X and stay open.
- **Player keys stop working**: after a menu closed, or after returning from picture-in-picture, the player's keys could do nothing until you clicked the video. They now always reach the player. Picture-in-picture takes the keys as soon as it opens; before, they went to the library behind it, where Space could start the video over in the main window.
- **10-second skips are exact**: the skip buttons and keys moved to the nearest keyframe, which in some files is many seconds off (a skip of 10 could move 19). They now move exactly 10 (or 30) seconds.
- **Picture-in-picture after the video changes shape**: when a video changed shape during playback, the window took the new shape but the picture and controls stayed laid out for the old one, with black bars, until you clicked it. It now redraws for its new size. The new size is also remembered.
- **Picture-in-picture stays on its screen when the video changes shape**: a big window could grow wider or taller than the screen, hiding its close button. It now shrinks to fit.
- **Picture-in-picture's hidden buttons on macOS**: while its controls were hidden, a click near a top corner of a picture-in-picture window in the background could close it, return to the full player or unpin it, instead of pausing. Hidden buttons now take no clicks.
- **Picture-in-picture no longer grows a pixel or two** each time it reopens or the video changes shape (macOS).
- **Picture-in-picture on macOS** shows its controls while the pointer moves over it, even while another app is active (before, only once you clicked it), and it can show over fullscreen apps when pinned, as the README already said. Clicking it no longer brings CrustyFin's main window forward, and returning to the full player brings CrustyFin in front of the app you were in. ([#6](https://github.com/denindavis01/CrustyFin/issues/6))
- **Paused picture-in-picture of a very wide or tall video** no longer redraws all the time, which used about a third more energy.
- **Player keys behind a dialog**: with Settings open over the player, keys such as Space and the arrows no longer pause or seek the video behind it.
- **Picture-in-picture scrub bar**: letting go of the button outside the window no longer leaves the scrub bar following the pointer.
- **Pointer in the player**: it is an arrow over the video instead of a pointing hand, and it hides when the controls do (on macOS it only changed shape before). Moving the mouse brings both back.
- **Picture-in-picture on macOS**: the window's close/minimize/zoom buttons no longer sit on top of its button for returning to the full player (it has its own close button), and it appears in Mission Control.

## [0.9.4] - 2026-12-20

### Fixed
- **Window titles on Linux**: on Wayland, the main and picture-in-picture windows now give the desktop their titles, so taskbars and window lists show "CrustyFin", or the video's name for picture-in-picture, instead of no title. On X11, titles with characters outside Latin-1, such as the dash in the picture-in-picture title, now show correctly. ([#11](https://github.com/denindavis01/CrustyFin/issues/11))
- **Linux window-list icon**: `install.sh` also installs the icon under the app's ID, so window lists that look icons up that way, such as wf-shell's, can show the CrustyFin icon instead of a generic one. Run `./install.sh` again from the new release to add it. ([#11](https://github.com/denindavis01/CrustyFin/issues/11))
- **Title bar on GNOME (Wayland)**: the title bar and resize edges CrustyFin draws for desktops that draw none now actually appear. CrustyFin assumed GNOME would draw them, and GNOME has no way to say it won't, so the app's own title bar never turned on. It now asks the desktop whether it draws decorations and draws its own when it doesn't. Picture-in-picture's resize edges appear there too. ([#5](https://github.com/denindavis01/CrustyFin/issues/5))
- **External MPV on macOS 12–14**: mpv's macOS builds need macOS 15, so on older macOS CrustyFin no longer tries to start the MPV bundled with the app, and **Settings → MPV Engine & Hardware** no longer installs one that can't run; it explains why instead. CrustyFin uses an mpv you installed another way, for example with MacPorts (`sudo port install mpv`). The in-app player is unaffected.

## [0.9.3] - 2026-12-20

### Changed
- **Much lighter on the CPU and battery**: CrustyFin now redraws only when something on screen changes, and builds less each time. In scripted tests against 0.9.2, its UI thread used about 80% less processor time on Windows. On an M1 MacBook Air its UI thread used about 70% less processor time, and the app as a whole used about 80% less energy, including about 75% less during playback.
  - **Home sitting idle** no longer redraws on every screen refresh (60 or more times a second). It redraws about seven times a second to move the carousel's progress bar, and hardly at all when the carousel is scrolled away or turned off.
  - **During playback**, the window redraws once per video frame instead of once per screen refresh, and the library hidden under the player is no longer redrawn with every frame. Picture-in-picture works the same way.
  - **Home** builds only the sections and cards near the screen. Off-screen cards and sections are replaced by space of the same size, and cards further along a row load their artwork as you scroll near them.
  - **Library pages** sort and filter only when the list or your choices change, not on every scroll frame.
  - **Memory**: in the same Mac tests CrustyFin used up to about a quarter less memory on Home, and about 5% less on library pages and during playback.
  - **Release builds** use whole-program optimization (fat LTO).

### Fixed
- **Home carousel**: when you come back to Home, its progress bar carries on where it was instead of starting over, and the last slide change no longer plays again. The carousel also waits while the player is open.
- **Player timers after closing**: closing the player or picture-in-picture now stops their background timers. Before, each one kept waking the app 20 times a second until you quit.

## [0.9.2] - 2026-12-18

### Added
- **Title bar on GNOME (Wayland)**: GNOME draws no title bar or resize borders for apps that don't draw their own, so CrustyFin now does. Drag it to move the window, double-click it to maximize, right-click it for the window menu, and resize from any edge. Other desktops keep their own title bar. ([#5](https://github.com/denindavis01/CrustyFin/issues/5))
- **Title bar while watching** in **Settings → Audio & Subtitles** (Windows): **Hide With Controls** takes the title bar away whenever the player's controls hide, for watching or streaming in a window. The picture stays where it is, and moving the mouse brings the title bar back. ([#3](https://github.com/denindavis01/CrustyFin/issues/3))
- **Linux AppImage (`CrustyFin-x86_64.AppImage`)**: single-file executable published alongside the `.tar.gz` archive (uses system `mpv` / `libmpv2`, requires `glibc 2.39+`). Launching from an AppImage makes in-app update checks offer the AppImage and mark the download executable. ([#3](https://github.com/denindavis01/CrustyFin/issues/3), [#10](https://github.com/denindavis01/CrustyFin/pull/10))
- **Linux desktop installer (`install.sh`)**: installs `crustyfin`, its icon, and a `.desktop` entry with resolved paths so desktop launchers work reliably, plus `./install.sh --uninstall` to remove them. ([#7](https://github.com/denindavis01/CrustyFin/pull/7))
- **Picture-in-picture buffering overlay**: Picture-in-Picture now shows an animated loading/buffering pill while opening or buffering a stream.

### Changed
- **Picture-in-picture on macOS** now follows you to every desktop (Space) and can sit beside a fullscreen window. Its button for returning to the main player has its own icon instead of the fullscreen one. ([#6](https://github.com/denindavis01/CrustyFin/issues/6))
- **Faster playback start**: the player starts without holding up the window, and a show's next episode comes from one request instead of a search through recommendations and the full episode list. Seek-bar previews and the episode list load once the video is playing.
- **Posters load ahead**: the first posters of Movies and Shows download in the background from Home, so the pages open with their artwork.

### Fixed
- **Subtitles** move above the seek bar while the player's controls show, and back down when they hide. ([#1](https://github.com/denindavis01/CrustyFin/issues/1))
- **Choppy scrolling** in Movies, Shows and collections: only the rows near the screen are built, so scrolling stays smooth however far down the page you go. ([#9](https://github.com/denindavis01/CrustyFin/issues/9))
- **Trackpad scrolling** over a row of cards scrolls the page unless the swipe is mostly sideways. Before, any sideways movement made the row take over.
- **Cmd+Q** quits CrustyFin on macOS from anywhere, including the player and picture-in-picture, and saves the position of what's playing first. The app menu has **Quit CrustyFin**.
- **Picture-in-picture on Linux** can be moved by dragging its top strip, and resized from its edges on GNOME.
- **Linux launch & dock grouping**: release binaries now build on Ubuntu 24.04 (`glibc 2.39+`) with a CI guard against newer `glibc` requirements, and the main and picture-in-picture windows share `com.crustyfin.desktop` so they group cleanly under the `.desktop` launcher. ([#7](https://github.com/denindavis01/CrustyFin/pull/7), [#8](https://github.com/denindavis01/CrustyFin/issues/8))
- **Animated loading screens & spinners**: the inbuilt player's stream opening/buffering spinner (`"Opening stream in MPV..."` / `"Buffering..."`), Live TV loading and channel `"Tuning…"` indicators, Media Info, Edit Images (local, remote search, and downloads), Server Test button, Edit Metadata, Profiles & Servers profile list, and Server Dashboard session loader now animate smoothly instead of sitting static.

## [0.9.1] - 2026-12-17

### Added
- **Unified Library** in **Profiles & Servers** combines libraries for the current primary profile.
  - Choose one saved profile per server, or sign in with a password or Quick Connect. The linked account and connection status appear beside each server. Switching primary profiles loads a separate set of links.
  - If you tried an earlier build with a shared list of servers, choose the linked profiles again. Your saved accounts remain available.
  - Matching titles share a card with selectable **Video Versions**, including separate items on the same server. Conflicting provider IDs stay separate. Playback, subtitles, progress and editing use the selected copy and account.
  - Libraries with the same name and type share a tab. Shows can span servers, including split seasons. Home, search, Live TV, music and playlists use the linked libraries.
  - Each server loads independently. An offline primary server no longer blocks the others. A rejected primary sign-in requires reauthentication. Removing a profile removes its links.
  - CrustyFin checks the Jellyfin instance before reusing a sign-in at a local or remote address. Admin actions require confirmed rights on the target server.
- **Watched and favorite sync** in **Settings → Audio & Subtitles** have separate per-profile switches, both on by default. Turning a switch off limits those changes to the selected server. Copies on the same server still sync. Each version keeps its own resume position. CrustyFin reports partial failures.
- **Quick Connect sign-in**: **Use Quick Connect** on a sign-in page shows a code to approve from a device already signed in, so no password is typed.
- **Seek-bar previews** in the inbuilt player: hovering over or dragging the seek bar shows the frame at that point, above the time, when the server has generated trickplay images for the version playing (Jellyfin 10.9 or later). Times past the frames the server generated show the time only.
- **Remove from Continue Watching / Next Up**: hover a card on either row and press **×**, or right-click a title and choose the matching option. Each removal shows an **Undo** button for a few seconds.
  - Removing a title from **Continue Watching** clears its resume point on the server, so other Jellyfin apps also stop listing it. Playing it again starts from the beginning. Requires Jellyfin 10.9 or later.
  - Removing a show from **Next Up** hides it on this device for the current profile, because Jellyfin can't hide shows from Next Up. The show returns when you watch another episode in any app.

### Changed
- **Profiles & Servers** replaces the profile switcher, its **Manage Servers** mode and the **Settings → Servers** tab. Open it from the server or profile name in the top bar, or from the button at the top of Settings.
  - One page lists the profiles saved on this device (the signed-in one first), your servers and the Unified Library. Switching to a saved profile takes one click. Signing in, adding a server and editing one open as pages with a Back button.
  - Adding a server goes straight to its sign-in page, which says whether signing in switches CrustyFin to that server or adds it to your Unified Library, with a button for the other choice.
  - The server form asks for one address plus an optional other address, in either order; CrustyFin works out which one is the home address.
  - **Sign out** and **Forget** ask for a second click. Adding, editing or removing a server you aren't using no longer reloads Home.
  - Admins open the server dashboard from **Dashboard** on the server's row. The server name in the top bar now opens Profiles & Servers for everyone.
- Episode details and Home banners now separate the show, season and episode with chevrons. Choose the show to open its overview or the season to see its episodes. Music pages link back to their lists and identifiable album artists.
- Use the **×** button to dismiss a dialog. Clicking outside, releasing a text selection outside, pressing Escape or using mouse Back keeps the dialog open. Quick Search now has its own **×** button.
- **Escape** closes a details page or music drill-down but no longer moves between top-level tabs. Mouse Back/Forward, `Alt+Left` / `Alt+Right` and `Backspace` still walk the full history.
- Removed the **View Series** pill from episode details pages; the clickable show name and the **Go to Series** context-menu action remain.
- The inbuilt player's software renderer (always used on macOS and Linux) renders at up to 1080p again and hands each frame over without copying it. The Windows GPU path still renders at up to 4K.
- Going Back to **Live TV** refreshes the guide when it is more than a minute old.
- External players: VLC's HTTP password now comes from the OS random number generator, VLC / MPC-HC polling uses `reqwest` (no proxy, short timeouts), and Linux MPRIS polling reuses one D-Bus connection per playback.

### Fixed
- The top bar no longer flashes **Offline** while switching profiles, and the first-run setup's address field takes typing without a click first.
- **macOS:** music and the inbuilt player work without Homebrew, and no longer fail with "Failed loading libmpv from /Applications/IINA.app/…" when IINA is installed.
  - The Mac app now includes libmpv (mpv 0.36 from [media-kit/libmpv-darwin-build](https://github.com/media-kit/libmpv-darwin-build), macOS 11 or later). When Homebrew's `mpv` is installed, CrustyFin uses that newer libmpv instead. **Settings → MPV Engine & Hardware** can install it.
  - CrustyFin no longer uses IINA's libmpv, which can only load inside IINA.
  - If a libmpv copy won't load, CrustyFin tries the next one it found. If none load, the message names the file, gives the reason and says how to reinstall it.
  - When Homebrew is missing, the libmpv installer links to brew.sh instead of failing with a generic error.
- **Windows:** the zip release includes libmpv, so music and the inbuilt player work on first launch instead of asking you to install the engine. A copy installed from **Settings → MPV Engine & Hardware** still takes priority.
- **Linux:** CrustyFin finds the libmpv that Fedora and openSUSE install in `/usr/lib64`. **Settings → MPV Engine & Hardware** shows how to install libmpv with your package manager. It no longer shows "No compatible official MPV archive found", which appeared even when libmpv was installed.
- The inbuilt player and Picture-in-Picture no longer redraw 20 times a second while paused, buffering or opening a stream.
- The archive, music and episode search boxes follow **Font Size Scaling** immediately instead of after a restart.

### Removed
- Unused custom-player branches for `.app` bundles and bare command names (Settings only accepts executable files).

## [0.9.0] - 2026-12-15

### Fixed
- **Home Next Up Thumbnail Cards**:
  - Updated the Home **Next Up** carousel to render 16:9 landscape thumbnail cards matching **Continue Watching** (preferring episode/backdrop landscape artwork over series poster crops and displaying `Series • SxxExx` metadata).
  - Suppressed progress bar and remaining-time overlays on unstarted cards with `0` playback position.

## [0.8.0] - 2026-12-15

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

## [0.7.0] - 2026-12-13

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

## [0.6.0] - 2026-12-09

### Security
- Self-updater fails closed without a `SHA256SUMS.txt` entry, restricts downloads to trusted HTTPS GitHub release hosts, and caps download size.
- Moved Jellyfin access tokens out of image and stream URLs into `Authorization` headers (fixing 401 errors on Jellyfin 10.11+/12 `mpv` streams).
- Staged, PE-validated, and atomically swapped `libmpv` and `mpv` updates; disabled `ytdl`, scripts, and config in inbuilt `libmpv`.
- Hardened the release workflow with read-only default token permissions, SHA-pinned actions, and SHA-256-verified bundled `mpv` (`v0.42.0`).

### Fixed & Improved
- Paginated library queries instead of hard-capping results, added a panic hook, poison-tolerant SQLite access with in-memory cache fallback, connectivity monitoring with an offline badge, and automatic reload of failed images/pages once reconnected.
- Added ellipsis truncation, plain-text rendering of HTML/BBCode overviews, readable error messages, hidden admin-only actions for non-admin users, two-click sign-out, opaque music queue, stable Settings height, and caret placement fixes.

## [0.5.0] - 2026-12-06

### Added
- Theming engine with **System**, **Light**, and **Dark** modes, six built-in presets, custom hex theme editor, contrast/glass sliders, selectable interface fonts, and ambient backdrop color inheritance.
- Inbuilt music mini-player and updated brand logo assets.

## [0.4.0] - 2026-12-04

### Added
- Security hardening, dynamic hardware decoding (`hwdec`), public GitHub release updater, and cross-platform CI builds (Windows, macOS arm64/x64, Linux).

## [0.3.0] - 2026-12-01

### Added
- Inbuilt `libmpv` player, redesigned series layout, Picture-in-Picture mode, and UI polish.

[Unreleased]: https://github.com/denindavis01/CrustyFin/compare/v0.9.7...HEAD
[0.9.7]: https://github.com/denindavis01/CrustyFin/compare/v0.9.6...v0.9.7
[0.9.6]: https://github.com/denindavis01/CrustyFin/compare/v0.9.5...v0.9.6
[0.9.5]: https://github.com/denindavis01/CrustyFin/compare/v0.9.4...v0.9.5
[0.9.4]: https://github.com/denindavis01/CrustyFin/compare/v0.9.3...v0.9.4
[0.9.3]: https://github.com/denindavis01/CrustyFin/compare/v0.9.2...v0.9.3
[0.9.2]: https://github.com/denindavis01/CrustyFin/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/denindavis01/CrustyFin/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/denindavis01/CrustyFin/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/denindavis01/CrustyFin/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/denindavis01/CrustyFin/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/denindavis01/CrustyFin/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/denindavis01/CrustyFin/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/denindavis01/CrustyFin/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/denindavis01/CrustyFin/compare/v0.2.1...v0.3.0
