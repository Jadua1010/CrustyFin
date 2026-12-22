//! A system without media controls that CrustyFin knows.

use futures::channel::mpsc::UnboundedSender;
use gpui::Window;

use super::{MediaCommand, NowPlaying};

pub const FETCHES_ARTWORK: bool = false;

pub struct Controls;

impl Controls {
    pub fn new(
        _window: &Window,
        _commands: UnboundedSender<MediaCommand>,
    ) -> Result<Self, &'static str> {
        Err("not offered on this system")
    }

    pub fn show(&mut self, _now: Option<&NowPlaying>) {}

    pub fn set_artwork(&mut self, _url: &str, _bytes: Vec<u8>) {}
}
