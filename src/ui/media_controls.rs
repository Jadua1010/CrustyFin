//! Windows' media controls (System Media Transport Controls): the play/pause, next and previous
//! keys on keyboards, the media panel in the volume flyout and on the lock screen, and apps that
//! drive them remotely, such as KDE Connect on a phone (issue #13).
//!
//! The main window registers once. A loop on the UI thread then shows what is playing (a video in
//! the player or the picture-in-picture window, else the music player) and carries out the
//! buttons pressed. Windows hears only of what changed.

use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::unbounded;
use gpui::{App, AsyncApp, Entity, WeakEntity, Window};

use crate::backend::inbuilt_player::PlayerSnapshot;
use crate::backend::models::MediaItem;
use crate::ui::app_state::{CrustyFinState, compute_next_music_index};
use crate::ui::components::inbuilt_player_view::InbuiltPipView;

/// How often the panel is brought up to date while something plays.
const PLAYING_TICK: Duration = Duration::from_millis(500);
/// How often to look for something starting while nothing plays.
const IDLE_TICK: Duration = Duration::from_millis(1500);
/// Windows moves the position along by itself while playing; correct it when it is off by more.
const DRIFT_SECS: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Music,
}

/// A button pressed in the media controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    Next,
    /// Back to the start (music goes to the track before when near the start already).
    Previous,
    SeekTo(f64),
    /// Ends playback as the player's own close button does: the player or picture-in-picture
    /// closes, or the music stops.
    Stop,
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
}

/// Registers the main window for the media controls and keeps them in step with playback until
/// the app's state goes away. Does nothing where Windows doesn't offer them.
pub fn attach(window: &Window, state: WeakEntity<CrustyFinState>, cx: &mut App) {
    let (commands_tx, mut commands) = unbounded();
    let mut controls = match smtc::Controls::new(window, commands_tx) {
        Ok(controls) => controls,
        Err(err) => {
            log::warn!("media controls unavailable: {err}");
            return;
        }
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut showing_something = false;
        loop {
            let period = if showing_something {
                PLAYING_TICK
            } else {
                IDLE_TICK
            };
            let tick = std::pin::pin!(cx.background_executor().timer(period));
            let next_command = std::pin::pin!(commands.next());
            let command = match futures::future::select(next_command, tick).await {
                futures::future::Either::Left((Some(command), _)) => Some(command),
                futures::future::Either::Left((None, _)) => break,
                futures::future::Either::Right(_) => None,
            };
            let Ok(Some(now)) = cx.update(|cx| {
                let state = state.upgrade()?;
                if let Some(command) = command {
                    run_command(&state, command, cx);
                }
                Some(now_playing(state.read(cx), cx))
            }) else {
                break;
            };
            showing_something = now.is_some();
            controls.show(now.as_ref());
        }
        controls.show(None);
    })
    .detach();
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
    }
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
            let _ = pip.update(cx, |view, _, _| view.note_media_key());
        }
        match command {
            MediaCommand::Play => session.player.set_paused(false),
            MediaCommand::Pause => session.player.set_paused(true),
            MediaCommand::Previous => session.player.seek_absolute(0.0),
            MediaCommand::SeekTo(secs) => session.player.seek_absolute(secs),
            // The picture-in-picture window has no next episode to go to.
            MediaCommand::Next => {}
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
            MediaCommand::Next => state.music_next_track(false, cx),
            MediaCommand::Previous => state.music_prev_track(cx),
            MediaCommand::SeekTo(secs) => state.music_seek_absolute(secs, cx),
            MediaCommand::Stop => state.stop_music_player(cx),
        }
        cx.notify();
    });
}

/// Whether Windows' idea of the position needs correcting: it moves the position along at the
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

mod smtc {
    use std::time::Instant;

    use futures::channel::mpsc::UnboundedSender;
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
        SystemMediaTransportControls, SystemMediaTransportControlsButton,
        SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    };
    use windows::Storage::Streams::RandomAccessStreamReference;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::core::{HSTRING, Ref};

    use super::{Display, MediaCommand, MediaKind, NowPlaying, timeline_is_off};

    pub struct Controls {
        smtc: SystemMediaTransportControls,
        button_token: i64,
        seek_token: i64,
        /// What Windows was last told, and when its timeline was.
        shown: Option<(NowPlaying, Instant)>,
        enabled: bool,
    }

    impl Controls {
        pub fn new(
            window: &Window,
            commands: UnboundedSender<MediaCommand>,
        ) -> windows::core::Result<Self> {
            let hwnd = main_hwnd(window).ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_HANDLE)
            })?;
            let interop = windows::core::factory::<
                SystemMediaTransportControls,
                ISystemMediaTransportControlsInterop,
            >()?;
            let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };

            let buttons = commands.clone();
            let button_token = smtc.ButtonPressed(&TypedEventHandler::new(
                move |_, args: Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
                    let command = match args.ok()?.Button()? {
                        SystemMediaTransportControlsButton::Play => Some(MediaCommand::Play),
                        SystemMediaTransportControlsButton::Pause => Some(MediaCommand::Pause),
                        SystemMediaTransportControlsButton::Next => Some(MediaCommand::Next),
                        SystemMediaTransportControlsButton::Previous => {
                            Some(MediaCommand::Previous)
                        }
                        SystemMediaTransportControlsButton::Stop => Some(MediaCommand::Stop),
                        _ => None,
                    };
                    if let Some(command) = command {
                        let _ = buttons.unbounded_send(command);
                    }
                    Ok(())
                },
            ))?;
            let seek_token = smtc.PlaybackPositionChangeRequested(&TypedEventHandler::new(
                move |_, args: Ref<PlaybackPositionChangeRequestedEventArgs>| {
                    let to = args.ok()?.RequestedPlaybackPosition()?;
                    let secs = (to.Duration as f64 / 10_000_000.0).max(0.0);
                    let _ = commands.unbounded_send(MediaCommand::SeekTo(secs));
                    Ok(())
                },
            ))?;
            smtc.SetIsEnabled(false)?;
            Ok(Self {
                smtc,
                button_token,
                seek_token,
                shown: None,
                enabled: false,
            })
        }

        /// Brings the panel up to date with what is playing, or takes it away.
        pub fn show(&mut self, now: Option<&NowPlaying>) {
            if let Err(err) = self.try_show(now) {
                log::warn!("media controls update failed: {err}");
                // Start over next time rather than trusting what Windows was told.
                self.shown = None;
            }
        }

        fn try_show(&mut self, now: Option<&NowPlaying>) -> windows::core::Result<()> {
            let Some(now) = now else {
                if self.enabled {
                    self.enabled = false;
                    self.shown = None;
                    self.smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
                    let updater = self.smtc.DisplayUpdater()?;
                    updater.ClearAll()?;
                    updater.Update()?;
                    self.smtc.SetIsEnabled(false)?;
                }
                return Ok(());
            };
            if !self.enabled {
                self.smtc.SetIsEnabled(true)?;
                self.smtc.SetIsPlayEnabled(true)?;
                self.smtc.SetIsPauseEnabled(true)?;
                self.smtc.SetIsPreviousEnabled(true)?;
                self.smtc.SetIsStopEnabled(true)?;
                self.enabled = true;
            }
            let last = self.shown.as_ref();
            let new_item = last.is_none_or(|(last, _)| last.display != now.display);
            if new_item {
                self.show_display(&now.display)?;
            }
            if last.is_none_or(|(last, _)| last.can_next != now.can_next) {
                self.smtc.SetIsNextEnabled(now.can_next)?;
            }
            let status_changed = last.is_none_or(|(last, _)| last.playing != now.playing);
            if status_changed {
                self.smtc.SetPlaybackStatus(if now.playing {
                    MediaPlaybackStatus::Playing
                } else {
                    MediaPlaybackStatus::Paused
                })?;
            }
            let resend_timeline = new_item
                || status_changed
                || last.is_none_or(|(last, sent_at)| {
                    timeline_is_off(last, now, sent_at.elapsed().as_secs_f64())
                });
            if resend_timeline {
                self.show_timeline(now)?;
                self.shown = Some((now.clone(), Instant::now()));
            } else if let Some((shown, _)) = self.shown.as_mut() {
                // Keep the timeline Windows was last given: the drift check measures from it.
                shown.can_next = now.can_next;
            }
            Ok(())
        }

        fn show_display(&self, display: &Display) -> windows::core::Result<()> {
            let updater = self.smtc.DisplayUpdater()?;
            updater.ClearAll()?;
            match display.kind {
                MediaKind::Video => {
                    updater.SetType(MediaPlaybackType::Video)?;
                    let video = updater.VideoProperties()?;
                    video.SetTitle(&HSTRING::from(display.title.as_str()))?;
                    video.SetSubtitle(&HSTRING::from(display.subtitle.as_str()))?;
                }
                MediaKind::Music => {
                    updater.SetType(MediaPlaybackType::Music)?;
                    let music = updater.MusicProperties()?;
                    music.SetTitle(&HSTRING::from(display.title.as_str()))?;
                    music.SetArtist(&HSTRING::from(display.subtitle.as_str()))?;
                    music.SetAlbumTitle(&HSTRING::from(display.album.as_str()))?;
                    music.SetAlbumArtist(&HSTRING::from(display.album_artist.as_str()))?;
                }
            }
            if let Some(url) = display.artwork_url.as_deref() {
                // Windows fetches the picture itself; a server it can't reach just leaves it out.
                if let Ok(uri) = Uri::CreateUri(&HSTRING::from(url)) {
                    let _ = RandomAccessStreamReference::CreateFromUri(&uri)
                        .and_then(|picture| updater.SetThumbnail(&picture));
                }
            }
            updater.Update()
        }

        fn show_timeline(&self, now: &NowPlaying) -> windows::core::Result<()> {
            let span = |secs: f64| TimeSpan {
                Duration: (secs.max(0.0) * 10_000_000.0) as i64,
            };
            let end = now.duration_secs.max(now.position_secs);
            let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
            timeline.SetStartTime(span(0.0))?;
            timeline.SetMinSeekTime(span(0.0))?;
            timeline.SetEndTime(span(end))?;
            timeline.SetMaxSeekTime(span(end))?;
            timeline.SetPosition(span(now.position_secs))?;
            self.smtc.UpdateTimelineProperties(&timeline)?;
            if now.speed > 0.0 {
                self.smtc.SetPlaybackRate(now.speed)?;
            }
            Ok(())
        }
    }

    impl Drop for Controls {
        fn drop(&mut self) {
            let _ = self.smtc.RemoveButtonPressed(self.button_token);
            let _ = self
                .smtc
                .RemovePlaybackPositionChangeRequested(self.seek_token);
            let _ = self.smtc.SetIsEnabled(false);
        }
    }

    fn main_hwnd(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(HWND(win32.hwnd.get() as *mut core::ffi::c_void))
    }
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
