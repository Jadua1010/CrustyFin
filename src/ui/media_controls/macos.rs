//! macOS's Now Playing: the media panel in Control Center and on the lock screen, the media keys
//! on the keyboard, and AirPods and other headphones.
//!
//! What plays goes to `MPNowPlayingInfoCenter`, which moves the position along by itself at the
//! playback rate. The buttons come from `MPRemoteCommandCenter`, which calls back on the main
//! thread, where the UI loop runs.

use std::ptr::NonNull;
use std::time::Instant;

use block2::RcBlock;
use futures::channel::mpsc::UnboundedSender;
use gpui::Window;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::NSImage;
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSData, NSMutableDictionary, NSNumber, NSString};
use objc2_media_player::{
    MPChangePlaybackPositionCommandEvent, MPMediaItemArtwork, MPMediaItemPropertyAlbumArtist,
    MPMediaItemPropertyAlbumTitle, MPMediaItemPropertyArtist, MPMediaItemPropertyArtwork,
    MPMediaItemPropertyPlaybackDuration, MPMediaItemPropertyTitle, MPNowPlayingInfoCenter,
    MPNowPlayingInfoMediaType, MPNowPlayingInfoPropertyDefaultPlaybackRate,
    MPNowPlayingInfoPropertyElapsedPlaybackTime, MPNowPlayingInfoPropertyMediaType,
    MPNowPlayingInfoPropertyPlaybackRate, MPNowPlayingPlaybackState, MPRemoteCommand,
    MPRemoteCommandCenter, MPRemoteCommandEvent, MPRemoteCommandHandlerStatus,
};

use super::{MediaCommand, MediaKind, NowPlaying, timeline_is_off};

/// Now Playing takes the picture itself, not its address.
pub const FETCHES_ARTWORK: bool = true;

/// The size artwork is offered at when the picture doesn't say.
const DEFAULT_ARTWORK_SIDE: f64 = 600.0;

pub struct Controls {
    info: Retained<MPNowPlayingInfoCenter>,
    commands: Retained<MPRemoteCommandCenter>,
    /// Each command with the handler added to it, to take off again.
    handlers: Vec<(Retained<MPRemoteCommand>, Retained<AnyObject>)>,
    /// What Now Playing was last told, and when its position was.
    shown: Option<(NowPlaying, Instant)>,
    /// The picture fetched from this artwork address.
    artwork: Option<(String, Retained<MPMediaItemArtwork>)>,
    enabled: bool,
}

impl Controls {
    pub fn new(_window: &Window, commands: UnboundedSender<MediaCommand>) -> Result<Self, String> {
        Ok(Self::register(commands))
    }

    fn register(sender: UnboundedSender<MediaCommand>) -> Self {
        let info = unsafe { MPNowPlayingInfoCenter::defaultCenter() };
        let commands = unsafe { MPRemoteCommandCenter::sharedCommandCenter() };
        let mut handlers = Vec::new();
        let mut add =
            |command: Retained<MPRemoteCommand>,
             to_command: fn(&MPRemoteCommandEvent) -> Option<MediaCommand>| {
                let sender = sender.clone();
                let handler = RcBlock::new(move |event: NonNull<MPRemoteCommandEvent>| {
                    let event = unsafe { event.as_ref() };
                    match to_command(event) {
                        Some(command) if sender.unbounded_send(command).is_ok() => {
                            MPRemoteCommandHandlerStatus::Success
                        }
                        _ => MPRemoteCommandHandlerStatus::CommandFailed,
                    }
                });
                let target = unsafe { command.addTargetWithHandler(&handler) };
                // Off until something plays, so the keys go to other apps meanwhile.
                unsafe { command.setEnabled(false) };
                handlers.push((command, target));
            };
        unsafe {
            add(commands.playCommand(), |_| Some(MediaCommand::Play));
            add(commands.pauseCommand(), |_| Some(MediaCommand::Pause));
            add(commands.togglePlayPauseCommand(), |_| {
                Some(MediaCommand::PlayPause)
            });
            add(commands.nextTrackCommand(), |_| Some(MediaCommand::Next));
            add(commands.previousTrackCommand(), |_| {
                Some(MediaCommand::Previous)
            });
            add(commands.stopCommand(), |_| Some(MediaCommand::Stop));
            add(
                Retained::into_super(commands.changePlaybackPositionCommand()),
                |event| {
                    let event = event.downcast_ref::<MPChangePlaybackPositionCommandEvent>()?;
                    let secs = unsafe { event.positionTime() };
                    secs.is_finite()
                        .then(|| MediaCommand::SeekTo(secs.max(0.0)))
                },
            );
        }
        Self {
            info,
            commands,
            handlers,
            shown: None,
            artwork: None,
            enabled: false,
        }
    }

    /// Brings Now Playing up to date with what is playing, or takes it away.
    pub fn show(&mut self, now: Option<&NowPlaying>) {
        let Some(now) = now else {
            if self.enabled {
                self.enabled = false;
                self.shown = None;
                self.set_commands_enabled(false);
                unsafe {
                    self.info.setNowPlayingInfo(None);
                    self.info
                        .setPlaybackState(MPNowPlayingPlaybackState::Stopped);
                }
            }
            return;
        };
        if !self.enabled {
            self.enabled = true;
            self.shown = None;
            self.set_commands_enabled(true);
        }
        let last = self.shown.as_ref();
        if last.is_none_or(|(last, _)| last.can_next != now.can_next) {
            unsafe { self.commands.nextTrackCommand().setEnabled(now.can_next) };
        }
        let resend = last.is_none_or(|(last, sent_at)| {
            last.display != now.display
                || last.playing != now.playing
                || timeline_is_off(last, now, sent_at.elapsed().as_secs_f64())
        });
        if resend {
            self.publish(now);
            self.shown = Some((now.clone(), Instant::now()));
        } else if let Some((shown, _)) = self.shown.as_mut() {
            // Keep the timeline Now Playing was last given: the drift check measures from it.
            shown.can_next = now.can_next;
        }
    }

    /// Takes the picture downloaded for an artwork address, and shows it if it belongs to what
    /// is showing.
    pub fn set_artwork(&mut self, url: &str, bytes: Vec<u8>) {
        let Some(artwork) = artwork_from(&bytes) else {
            log::debug!("media controls artwork: not a picture macOS can read");
            return;
        };
        self.artwork = Some((url.to_string(), artwork));
        let showing_it = self
            .shown
            .as_ref()
            .is_some_and(|(shown, _)| shown.display.artwork_url.as_deref() == Some(url));
        if showing_it {
            // Sent again in full on the next `show`.
            self.shown = None;
        }
    }

    fn set_commands_enabled(&self, enabled: bool) {
        for (command, _) in &self.handlers {
            unsafe { command.setEnabled(enabled) };
        }
    }

    /// Tells Now Playing everything about `now`: it takes the whole description each time.
    fn publish(&self, now: &NowPlaying) {
        let display = &now.display;
        let info = NSMutableDictionary::<NSString, AnyObject>::new();
        unsafe {
            put_text(&info, MPMediaItemPropertyTitle, &display.title);
            put_text(&info, MPMediaItemPropertyArtist, &display.subtitle);
            put_text(&info, MPMediaItemPropertyAlbumTitle, &display.album);
            put_text(&info, MPMediaItemPropertyAlbumArtist, &display.album_artist);
            let media_type = match display.kind {
                MediaKind::Video => MPNowPlayingInfoMediaType::Video,
                MediaKind::Music => MPNowPlayingInfoMediaType::Audio,
            };
            put(
                &info,
                MPNowPlayingInfoPropertyMediaType,
                &NSNumber::new_usize(media_type.0),
            );
            if now.duration_secs > 0.0 {
                put(
                    &info,
                    MPMediaItemPropertyPlaybackDuration,
                    &NSNumber::new_f64(now.duration_secs.max(now.position_secs)),
                );
            }
            put(
                &info,
                MPNowPlayingInfoPropertyElapsedPlaybackTime,
                &NSNumber::new_f64(now.position_secs.max(0.0)),
            );
            // The rate moves the position along; none while paused.
            let rate = if now.playing { now.speed.max(0.0) } else { 0.0 };
            put(
                &info,
                MPNowPlayingInfoPropertyPlaybackRate,
                &NSNumber::new_f64(rate),
            );
            put(
                &info,
                MPNowPlayingInfoPropertyDefaultPlaybackRate,
                &NSNumber::new_f64(1.0),
            );
            if let Some((url, artwork)) = &self.artwork
                && display.artwork_url.as_deref() == Some(url.as_str())
            {
                put(&info, MPMediaItemPropertyArtwork, artwork);
            }
            self.info.setNowPlayingInfo(Some(&info));
            self.info.setPlaybackState(if now.playing {
                MPNowPlayingPlaybackState::Playing
            } else {
                MPNowPlayingPlaybackState::Paused
            });
        }
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        for (command, target) in &self.handlers {
            unsafe {
                command.removeTarget(Some(&**target));
                command.setEnabled(false);
            }
        }
        unsafe {
            self.info.setNowPlayingInfo(None);
            self.info
                .setPlaybackState(MPNowPlayingPlaybackState::Stopped);
        }
    }
}

fn put(info: &NSMutableDictionary<NSString, AnyObject>, key: &NSString, value: &AnyObject) {
    unsafe { info.setObject_forKey(value, ProtocolObject::from_ref(key)) };
}

/// Leaves out an empty line rather than showing a blank one.
fn put_text(info: &NSMutableDictionary<NSString, AnyObject>, key: &NSString, text: &str) {
    if !text.is_empty() {
        put(info, key, &NSString::from_str(text));
    }
}

/// Now Playing's artwork for a downloaded picture, if macOS can read it.
fn artwork_from(bytes: &[u8]) -> Option<Retained<MPMediaItemArtwork>> {
    let data = NSData::with_bytes(bytes);
    let image = NSImage::initWithData(NSImage::alloc(), &data)?;
    let size = image.size();
    let bounds = if size.width > 0.0 && size.height > 0.0 {
        size
    } else {
        CGSize::new(DEFAULT_ARTWORK_SIDE, DEFAULT_ARTWORK_SIDE)
    };
    // Asked for at any size, the one picture is offered: macOS scales it.
    let handler = RcBlock::new(move |_size: CGSize| NonNull::from(&*image));
    Some(unsafe {
        MPMediaItemArtwork::initWithBoundsSize_requestHandler(
            MPMediaItemArtwork::alloc(),
            bounds,
            &handler,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::media_controls::Display;
    use objc2_foundation::NSDictionary;

    /// A 1×1 PNG.
    const PIXEL_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8,
        0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn episode(playing: bool, position_secs: f64) -> NowPlaying {
        NowPlaying {
            display: Display {
                kind: MediaKind::Video,
                item_id: "ep1".into(),
                title: "Pilot".into(),
                subtitle: "The Show · S1 E2".into(),
                album: String::new(),
                album_artist: String::new(),
                artwork_url: Some("http://server/Items/ep1/Images/Primary".into()),
            },
            playing,
            can_next: true,
            position_secs,
            duration_secs: 1200.0,
            speed: 1.0,
            volume: 40.0,
        }
    }

    fn text(info: &NSDictionary<NSString, AnyObject>, key: &NSString) -> Option<String> {
        let value = info.objectForKey(key)?;
        Some(value.downcast::<NSString>().ok()?.to_string())
    }

    fn number(info: &NSDictionary<NSString, AnyObject>, key: &NSString) -> Option<f64> {
        let value = info.objectForKey(key)?;
        Some(value.downcast::<NSNumber>().ok()?.as_f64())
    }

    #[test]
    #[ignore = "uses this Mac's Now Playing; run on a Mac with `cargo test -- --ignored now_playing`"]
    fn now_playing_shows_what_plays_and_clears_after() {
        let (sender, _commands) = futures::channel::mpsc::unbounded();
        let mut controls = Controls::register(sender);
        let center = unsafe { MPNowPlayingInfoCenter::defaultCenter() };
        let command_center = unsafe { MPRemoteCommandCenter::sharedCommandCenter() };

        controls.show(Some(&episode(true, 100.0)));
        let info = unsafe { center.nowPlayingInfo() }.expect("Now Playing has the episode");
        unsafe {
            assert_eq!(
                text(&info, MPMediaItemPropertyTitle).as_deref(),
                Some("Pilot")
            );
            assert_eq!(
                text(&info, MPMediaItemPropertyArtist).as_deref(),
                Some("The Show · S1 E2")
            );
            assert_eq!(text(&info, MPMediaItemPropertyAlbumTitle), None);
            assert_eq!(
                number(&info, MPMediaItemPropertyPlaybackDuration),
                Some(1200.0)
            );
            assert_eq!(
                number(&info, MPNowPlayingInfoPropertyElapsedPlaybackTime),
                Some(100.0)
            );
            assert_eq!(
                number(&info, MPNowPlayingInfoPropertyPlaybackRate),
                Some(1.0)
            );
            assert_eq!(
                number(&info, MPNowPlayingInfoPropertyMediaType),
                Some(MPNowPlayingInfoMediaType::Video.0 as f64)
            );
            assert!(info.objectForKey(MPMediaItemPropertyArtwork).is_none());
            assert_eq!(center.playbackState(), MPNowPlayingPlaybackState::Playing);
            assert!(command_center.playCommand().isEnabled());
            assert!(command_center.nextTrackCommand().isEnabled());
        }

        // The picture arrives and goes in with the rest.
        controls.set_artwork("http://server/Items/ep1/Images/Primary", PIXEL_PNG.to_vec());
        controls.show(Some(&episode(true, 100.5)));
        let info = unsafe { center.nowPlayingInfo() }.expect("Now Playing still has it");
        assert!(unsafe { info.objectForKey(MPMediaItemPropertyArtwork) }.is_some());

        // Paused: the position stops where it is.
        controls.show(Some(&episode(false, 101.0)));
        let info = unsafe { center.nowPlayingInfo() }.expect("Now Playing still has it");
        unsafe {
            assert_eq!(
                number(&info, MPNowPlayingInfoPropertyPlaybackRate),
                Some(0.0)
            );
            assert_eq!(
                number(&info, MPNowPlayingInfoPropertyElapsedPlaybackTime),
                Some(101.0)
            );
            assert_eq!(center.playbackState(), MPNowPlayingPlaybackState::Paused);
        }

        // Nothing plays: gone, and the keys go back to other apps.
        controls.show(None);
        assert!(unsafe { center.nowPlayingInfo() }.is_none_or(|info| info.count() == 0));
        unsafe {
            assert_eq!(center.playbackState(), MPNowPlayingPlaybackState::Stopped);
            assert!(!command_center.playCommand().isEnabled());
        }
    }
}
