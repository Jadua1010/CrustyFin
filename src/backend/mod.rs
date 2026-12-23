pub mod app_updater;
pub mod audio_ranker;
pub mod cache;
pub mod credits;
pub mod federation;
pub mod inbuilt_player;
pub mod jellyfin;
pub mod languages;
pub mod metadata;
pub mod models;
pub mod mpv_runner;
pub mod normalizer;
pub mod remote_control;
pub mod seerr;
pub mod wake_lock;

pub const REQUIRED_JELLYFIN_URL: &str = "http://play.jaduastudios.com:8096";
pub const SEERR_URL: &str = "http://play.jaduastudios.com:5055";
