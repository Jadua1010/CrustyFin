//! Windows' System Media Transport Controls: the media keys on keyboards and headsets, the media
//! panel in the volume flyout and on the lock screen, and remotes such as KDE Connect on a phone
//! (issue #13).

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

/// Windows fetches the artwork itself from its address.
pub const FETCHES_ARTWORK: bool = false;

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
                    SystemMediaTransportControlsButton::Previous => Some(MediaCommand::Previous),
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

    /// Windows fetches the artwork itself (`FETCHES_ARTWORK`), so there is nothing to take.
    pub fn set_artwork(&mut self, _url: &str, _bytes: Vec<u8>) {}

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
