//! The system's media controls: what is playing, with its title, artwork and position, and the
//! play/pause, next, previous and stop buttons, wherever the system offers them.
//!
//! - Windows: System Media Transport Controls, used by the media keys, the media panel in the
//!   volume flyout and on the lock screen, and remotes such as KDE Connect on a phone (#13).
//! - macOS: Now Playing in Control Center and on the lock screen, the media keys and AirPods.
//! - Linux: MPRIS on the session bus, used by GNOME, KDE Plasma, KDE Connect and the media keys.
//!
//! The main window registers once. A loop on the UI thread then shows what is playing (a video in
//! the player or the picture-in-picture window, else the music player) and carries out the
//! buttons pressed. The system hears only of what changed.

use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::http_client::AsyncBody;
use gpui::{AnyWindowHandle, App, AsyncApp, Entity, WeakEntity, Window};

use crate::backend::inbuilt_player::{InbuiltMpvPlayer, PlayerSnapshot};
use crate::backend::models::MediaItem;
use crate::ui::app_state::{CrustyFinState, compute_next_music_index};
use crate::ui::components::inbuilt_player_view::InbuiltPipView;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod mpris;
#[cfg(target_os = "windows")]
mod smtc;
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod unsupported;

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "linux")]
use mpris as platform;
#[cfg(target_os = "windows")]
use smtc as platform;
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
use unsupported as platform;

/// How often the controls are brought up to date while something plays.
const PLAYING_TICK: Duration = Duration::from_millis(500);
/// How often to look for something starting while nothing plays.
const IDLE_TICK: Duration = Duration::from_millis(1500);
/// The system moves the position along by itself while playing; correct it when it is off by more.
const DRIFT_SECS: f64 = 2.0;
/// Artwork is asked for at about this size, enough for the biggest of the systems' panels.
const ARTWORK_SIZE_PX: u32 = 600;
/// Artwork bigger than this is left out rather than held in memory.
const MAX_ARTWORK_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Music,
}

/// A button pressed in the media controls.
#[derive(Clone, Copy, Debug, PartialEq)]
// Only Linux's controls send every one: the others have no volume or window to raise.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum MediaCommand {
    Play,
    Pause,
    /// Headphones and AirPods send one button for both.
    PlayPause,
    Next,
    /// Back to the start (music goes to the track before when near the start already).
    Previous,
    SeekTo(f64),
    /// Ends playback as the player's own close button does: the player or picture-in-picture
    /// closes, or the music stops.
    Stop,
    /// The volume in percent, from Linux's media controls.
    SetVolume(f64),
    /// Brings CrustyFin's window to the front, from Linux's media controls.
    Raise,
}

/// The title, artwork and buttons to show; changing any of them redraws the panel.
#[derive(Clone, Debug, PartialEq)]
struct Display {
    kind: MediaKind,
    item_id: String,
    title: String,
    /// Video: the show, season and episode, or the year. Music: the artist.
    subtitle: String,
    album: String,
    album_artist: String,
    artwork_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct NowPlaying {
    display: Display,
    playing: bool,
    can_next: bool,
    position_secs: f64,
    duration_secs: f64,
    speed: f64,
    /// In percent; 0 while muted.
    volume: f64,
}

enum Event {
    Command(MediaCommand),
    /// Artwork downloaded for the systems that take the picture rather than its address.
    Artwork { url: String, bytes: Vec<u8> },
}

/// Registers with the system's media controls and keeps them in step with playback until the
/// app's state goes away. Does nothing where the system doesn't offer them.
pub fn attach(window: &Window, state: WeakEntity<CrustyFinState>, cx: &mut App) {
    let (commands_tx, commands) = unbounded();
    let mut controls = match platform::Controls::new(window, commands_tx) {
        Ok(controls) => controls,
        Err(err) => {
            log::warn!("media controls unavailable: {err}");
            return;
        }
    };
    let main_window = window.window_handle();
    let (artwork_tx, artwork) = unbounded();
    let mut events = futures::stream::select(
        commands.map(Event::Command),
        artwork.map(|(url, bytes)| Event::Artwork { url, bytes }),
    );
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut showing_something = false;
        let mut artwork_asked_for: Option<String> = None;
        loop {
            let period = if showing_something {
                PLAYING_TICK
            } else {
                IDLE_TICK
            };
            let tick = std::pin::pin!(cx.background_executor().timer(period));
            let next_event = std::pin::pin!(events.next());
            let command = match futures::future::select(next_event, tick).await {
                futures::future::Either::Left((Some(Event::Command(command)), _)) => Some(command),
                futures::future::Either::Left((Some(Event::Artwork { url, bytes }), _)) => {
                    controls.set_artwork(&url, bytes);
                    None
                }
                futures::future::Either::Left((None, _)) => break,
                futures::future::Either::Right(_) => None,
            };
            let Ok(Some(now)) = cx.update(|cx| {
                let state = state.upgrade()?;
                match command {
                    Some(MediaCommand::Raise) => raise(&state, main_window, cx),
                    Some(command) => run_command(&state, command, cx),
                    None => {}
                }
                Some(now_playing(state.read(cx), cx))
            }) else {
                break;
            };
            showing_something = now.is_some();
            if platform::fetches_artwork() {
                let wanted = now.as_ref().and_then(|now| now.display.artwork_url.clone());
                if wanted != artwork_asked_for {
                    if let Some(url) = wanted.clone() {
                        fetch_artwork(url, artwork_tx.clone(), cx);
                    }
                    artwork_asked_for = wanted;
                }
            }
            controls.show(now.as_ref());
        }
        controls.show(None);
    })
    .detach();
}

/// Downloads the artwork for a system that wants the picture itself, and hands it to the loop.
fn fetch_artwork(url: String, done: UnboundedSender<(String, Vec<u8>)>, cx: &mut AsyncApp) {
    let Ok(client) = cx.update(|cx| cx.http_client()) else {
        return;
    };
    let request = sized_artwork_url(&url);
    cx.background_executor()
        .spawn(async move {
            let mut response = match client.get(&request, AsyncBody::empty(), true).await {
                Ok(response) if response.status().is_success() => response,
                Ok(response) => {
                    log::debug!("media controls artwork: HTTP {}", response.status());
                    return;
                }
                Err(err) => {
                    log::debug!("media controls artwork: {err}");
                    return;
                }
            };
            let mut bytes = Vec::new();
            let read = futures::AsyncReadExt::read_to_end(response.body_mut(), &mut bytes).await;
            if read.is_ok() && !bytes.is_empty() && bytes.len() <= MAX_ARTWORK_BYTES {
                let _ = done.unbounded_send((url, bytes));
            }
        })
        .detach();
}

/// The artwork's address asking the server for a picture about `ARTWORK_SIZE_PX` across, unless it
/// already names a size.
fn sized_artwork_url(url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else {
        return url.to_string();
    };
    let sized = parsed.query_pairs().any(|(key, _)| {
        ["maxWidth", "maxHeight", "fillWidth", "fillHeight", "width", "height"]
            .iter()
            .any(|size| key.eq_ignore_ascii_case(size))
    });
    if !sized {
        let px = ARTWORK_SIZE_PX.to_string();
        parsed
            .query_pairs_mut()
            .append_pair("maxWidth", &px)
            .append_pair("maxHeight", &px);
    }
    parsed.into()
}

/// Brings the window that is playing to the front: picture-in-picture when it is open.
fn raise(state: &Entity<CrustyFinState>, main_window: AnyWindowHandle, cx: &mut App) {
    let target = state.read(cx).active_pip_window.unwrap_or(main_window);
    let _ = target.update(cx, |_, window, _| window.activate_window());
}

/// What is playing: a video before music, since starting one stops the other.
fn now_playing(state: &CrustyFinState, cx: &App) -> Option<NowPlaying> {
    if let Some(view) = state.active_inbuilt_player.as_ref() {
        let view = view.read(cx);
        if let Some(session) = view.media_session() {
            let snap = session.player.snapshot();
            return Some(video_now_playing(
                &session.item,
                &snap,
                view.has_next_episode(),
            ));
        }
    }
    if let Some(session) = state.active_pip_session.as_ref() {
        let snap = session.player.snapshot();
        return Some(video_now_playing(&session.item, &snap, false));
    }
    let music = state.music_player.as_ref()?;
    let snap = music.player.snapshot();
    let item = &music.current_item;
    let can_next = compute_next_music_index(
        music.queue.len(),
        music.current_index,
        music.shuffle,
        &music.shuffle_order,
        music.repeat,
        false,
    )
    .is_some();
    Some(NowPlaying {
        display: Display {
            kind: MediaKind::Music,
            item_id: item.id.clone(),
            title: item.title.clone(),
            subtitle: music_artist(item),
            album: item.album.clone().unwrap_or_default(),
            album_artist: item.album_artist.clone().unwrap_or_default(),
            artwork_url: artwork_url(item),
        },
        playing: !snap.paused,
        can_next,
        position_secs: snap.position_secs,
        duration_secs: duration_secs(&snap, item),
        speed: snap.speed,
        volume: heard_volume(&snap),
    })
}

fn video_now_playing(item: &MediaItem, snap: &PlayerSnapshot, can_next: bool) -> NowPlaying {
    let (title, subtitle) = video_labels(item);
    NowPlaying {
        display: Display {
            kind: MediaKind::Video,
            item_id: item.id.clone(),
            title,
            subtitle,
            album: String::new(),
            album_artist: String::new(),
            artwork_url: artwork_url(item),
        },
        playing: !snap.paused,
        can_next,
        position_secs: snap.position_secs,
        duration_secs: duration_secs(snap, item),
        speed: snap.speed,
        volume: heard_volume(snap),
    }
}

/// The volume as heard: none while muted.
fn heard_volume(snap: &PlayerSnapshot) -> f64 {
    if snap.muted { 0.0 } else { snap.volume.clamp(0.0, 100.0) }
}

/// An episode shows its own title over "Show · S1 E2"; a film shows its year underneath.
fn video_labels(item: &MediaItem) -> (String, String) {
    let series = item.series_title.as_deref().filter(|s| !s.is_empty());
    let is_episode = item
        .media_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("Episode"))
        || (series.is_some() && item.episode_number.is_some());
    let subtitle = match series {
        Some(series) if is_episode => match (item.season_number, item.episode_number) {
            (Some(season), Some(episode)) => format!("{series} · S{season} E{episode}"),
            (None, Some(episode)) => format!("{series} · E{episode}"),
            _ => series.to_string(),
        },
        _ if item.year > 0 => item.year.to_string(),
        _ => String::new(),
    };
    (item.title.clone(), subtitle)
}

/// The artist line the music player shows.
fn music_artist(item: &MediaItem) -> String {
    item.album_artist
        .clone()
        .filter(|a| !a.is_empty())
        .or_else(|| {
            item.artists
                .as_ref()
                .map(|a| a.join(", "))
                .filter(|a| !a.is_empty())
        })
        .unwrap_or_default()
}

fn artwork_url(item: &MediaItem) -> Option<String> {
    [item.poster_url.as_str(), item.backdrop_url.as_str()]
        .into_iter()
        .find(|url| url.starts_with("http://") || url.starts_with("https://"))
        .map(str::to_string)
}

fn duration_secs(snap: &PlayerSnapshot, item: &MediaItem) -> f64 {
    if snap.duration_secs > 0.1 {
        snap.duration_secs
    } else {
        item.total_duration_seconds.unwrap_or(0).max(0) as f64
    }
}

/// Carries out a button press on whatever `now_playing` would show.
fn run_command(state: &Entity<CrustyFinState>, command: MediaCommand, cx: &mut App) {
    if let Some(view) = state.read(cx).active_inbuilt_player.clone()
        && view.read(cx).media_session().is_some()
    {
        view.update(cx, |view, cx| view.media_command(command, cx));
        return;
    }
    if let Some(session) = state.read(cx).active_pip_session.clone() {
        if let Some(pip) = state
            .read(cx)
            .active_pip_window
            .and_then(|window| window.downcast::<InbuiltPipView>())
        {
            let _ = pip.update(cx, |view, _, cx| view.media_command(command, cx));
            cx.refresh_windows();
            return;
        }
        match command {
            MediaCommand::Play => session.player.set_paused(false),
            MediaCommand::Pause => session.player.set_paused(true),
            MediaCommand::PlayPause => toggle_pause(&session.player),
            MediaCommand::Previous => session.player.seek_absolute(0.0),
            MediaCommand::SeekTo(secs) => session.player.seek_absolute(secs),
            MediaCommand::SetVolume(percent) => set_video_volume(&session.player, percent),
            // The picture-in-picture window has no next episode to go to.
            MediaCommand::Next | MediaCommand::Raise => {}
            MediaCommand::Stop => {
                state.update(cx, |state, cx| state.close_active_pip_window(true, cx));
            }
        }
        cx.refresh_windows();
        return;
    }
    state.update(cx, |state, cx| {
        let Some(music) = state.music_player.as_ref() else {
            return;
        };
        match command {
            MediaCommand::Play => music.player.set_paused(false),
            MediaCommand::Pause => music.player.set_paused(true),
            MediaCommand::PlayPause => toggle_pause(&music.player),
            MediaCommand::Next => state.music_next_track(false, cx),
            MediaCommand::Previous => state.music_prev_track(cx),
            MediaCommand::SeekTo(secs) => state.music_seek_absolute(secs, cx),
            // Through the music player's own setting, so its slider follows.
            MediaCommand::SetVolume(percent) => state.music_set_volume(percent, cx),
            MediaCommand::Stop => state.stop_music_player(cx),
            MediaCommand::Raise => {}
        }
        cx.notify();
    });
}

pub(crate) fn toggle_pause(player: &InbuiltMpvPlayer) {
    player.set_paused(!player.snapshot().paused);
}

/// Sets a video's volume as its slider does: turning it up from muted unmutes.
pub(crate) fn set_video_volume(player: &InbuiltMpvPlayer, percent: f64) {
    let percent = percent.clamp(0.0, 100.0);
    if percent > 0.0 && player.snapshot().muted {
        player.set_muted(false);
    }
    player.set_volume(percent);
}

/// Whether the system's idea of the position needs correcting: it moves the position along at the
/// playback speed by itself while playing, so only a seek or a stall puts it out.
fn timeline_is_off(last: &NowPlaying, now: &NowPlaying, elapsed_secs: f64) -> bool {
    let expected = if last.playing {
        last.position_secs + elapsed_secs * last.speed.max(0.0)
    } else {
        last.position_secs
    };
    (now.position_secs - expected).abs() > DRIFT_SECS
        || (now.duration_secs - last.duration_secs).abs() > 1.0
        || (now.speed - last.speed).abs() > 0.01
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> MediaItem {
        serde_json::from_value(serde_json::json!({
            "id": "ep1",
            "title": "Pilot",
            "year": 2019,
            "rating": "",
            "resolution": "",
            "audioCodec": "",
            "durationMinutes": 0,
            "overview": "",
            "genres": [],
            "backdropUrl": "",
            "posterUrl": "http://server/Items/ep1/Images/Primary?quality=90",
            "directPlaySupported": true,
        }))
        .expect("a minimal media item")
    }

    #[test]
    fn episodes_show_their_title_over_the_show_and_number() {
        let mut ep = item();
        ep.series_title = Some("The Show".into());
        ep.season_number = Some(2);
        ep.episode_number = Some(5);
        ep.media_type = Some("Episode".into());
        assert_eq!(
            video_labels(&ep),
            ("Pilot".into(), "The Show · S2 E5".into())
        );

        let film = item();
        assert_eq!(video_labels(&film), ("Pilot".into(), "2019".into()));
    }

    #[test]
    fn only_web_artwork_is_handed_to_windows() {
        let mut it = item();
        assert_eq!(
            artwork_url(&it).as_deref(),
            Some("http://server/Items/ep1/Images/Primary?quality=90")
        );
        it.poster_url = String::new();
        it.backdrop_url = "https://server/Items/ep1/Images/Backdrop/0".into();
        assert_eq!(
            artwork_url(&it).as_deref(),
            Some("https://server/Items/ep1/Images/Backdrop/0")
        );
        it.backdrop_url = String::new();
        assert_eq!(artwork_url(&it), None);
    }

    fn playing_at(position_secs: f64, playing: bool) -> NowPlaying {
        NowPlaying {
            display: Display {
                kind: MediaKind::Video,
                item_id: "ep1".into(),
                title: "Pilot".into(),
                subtitle: String::new(),
                album: String::new(),
                album_artist: String::new(),
                artwork_url: None,
            },
            playing,
            can_next: false,
            position_secs,
            duration_secs: 1200.0,
            speed: 1.0,
            volume: 40.0,
        }
    }

    #[test]
    fn the_timeline_is_resent_only_after_a_seek_or_a_stall() {
        // Playing on as Windows expects: nothing to send.
        assert!(!timeline_is_off(
            &playing_at(100.0, true),
            &playing_at(110.5, true),
            10.0
        ));
        // A seek ahead or back.
        assert!(timeline_is_off(
            &playing_at(100.0, true),
            &playing_at(160.0, true),
            10.0
        ));
        assert!(timeline_is_off(
            &playing_at(100.0, true),
            &playing_at(20.0, true),
            10.0
        ));
        // Stuck buffering while Windows counts on.
        assert!(timeline_is_off(
            &playing_at(100.0, true),
            &playing_at(100.0, true),
            10.0
        ));
        // Paused, the position stays put.
        assert!(!timeline_is_off(
            &playing_at(100.0, false),
            &playing_at(100.0, false),
            10.0
        ));
    }
}
