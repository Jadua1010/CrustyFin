use std::sync::Arc;

use super::super::inbuilt_player::InbuiltMpvPlayer;

#[derive(Clone)]
pub struct PlaybackController {
    player: Arc<InbuiltMpvPlayer>,
}

impl PlaybackController {
    pub fn new(player: Arc<InbuiltMpvPlayer>) -> Self {
        Self { player }
    }

    pub fn play(&self) {
        self.player.set_paused(false);
    }

    pub fn pause(&self) {
        self.player.set_paused(true);
    }

    pub fn seek(&self, position_secs: f64) {
        self.player.seek_absolute(position_secs);
    }

    pub fn stop(&self) {
        self.player.stop_playback();
    }
}
