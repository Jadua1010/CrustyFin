#![allow(dead_code)]

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, ElementId, Hsla, ImageSource, Img, IntoElement, Pixels, Resource,
    Styled, Svg, Transformation, img, percentage, px, svg,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconName {
    Activity,
    AlertCircle,
    ArrowLeft,
    ArrowRight,
    ArrowUpDown,
    Calendar,
    Check,
    CheckCircle2,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    Clock,
    CloudDownload,
    Copy,
    Cpu,
    Disc3,
    Edit3,
    FileVideo,
    Film,
    FolderTree,
    ExternalLink,
    Globe,
    Forward10,
    HardDrive,
    Heart,
    HeartFilled,
    Home,
    Image,
    Imdb,
    Info,
    KeyRound,
    Languages,
    Laptop,
    Layers,
    ListMusic,
    ListVideo,
    Loader2,
    Lock,
    LogIn,
    LogOut,
    Maximize2,
    Minimize2,
    MoreVertical,
    Music,
    Pin,
    PinOff,
    Pip,
    PipExit,
    Play,
    PlayFilled,
    Plus,
    Radio,
    RefreshCw,
    Repeat,
    RepeatOne,
    Rewind10,
    RotateCcw,
    RotateCw,
    RottenTomatoes,
    Search,
    Server,
    Settings,
    ShieldCheck,
    Shuffle,
    SkipBack,
    SkipForward,
    Smartphone,
    Sparkles,
    Square,
    SquareFilled,
    Star,
    StarFilled,
    Subtitles,
    Trash2,
    Tv,
    Tv2,
    User,
    Users,
    Video,
    Volume2,
    VolumeX,
    Wifi,
    Metacritic,
    Youtube,
    WindowMaximize,
    WindowMinimize,
    WindowRestore,
    X,
}

impl IconName {
    pub fn asset_path(self) -> &'static str {
        match self {
            Self::Activity => "icons/activity.svg",
            Self::AlertCircle => "icons/alert-circle.svg",
            Self::ArrowLeft => "icons/arrow-left.svg",
            Self::ArrowRight => "icons/arrow-right.svg",
            Self::ArrowUpDown => "icons/arrow-up-down.svg",
            Self::Calendar => "icons/calendar.svg",
            Self::Check => "icons/check.svg",
            Self::CheckCircle2 => "icons/check-circle2.svg",
            Self::ChevronDown => "icons/chevron-down.svg",
            Self::ChevronLeft => "icons/chevron-left.svg",
            Self::ChevronRight => "icons/chevron-right.svg",
            Self::Clock => "icons/clock.svg",
            Self::CloudDownload => "icons/cloud-download.svg",
            Self::Copy => "icons/copy.svg",
            Self::Cpu => "icons/cpu.svg",
            Self::Disc3 => "icons/disc3.svg",
            Self::Edit3 => "icons/edit3.svg",
            Self::FileVideo => "icons/file-video.svg",
            Self::Film => "icons/film.svg",
            Self::FolderTree => "icons/folder-tree.svg",
            Self::ExternalLink => "icons/external-link.svg",
            Self::Globe => "icons/globe.svg",
            Self::Forward10 => "icons/forward-10.svg",
            Self::HardDrive => "icons/hard-drive.svg",
            Self::Heart => "icons/heart.svg",
            Self::HeartFilled => "icons/heart-filled.svg",
            Self::Home => "icons/home.svg",
            Self::Image => "icons/image.svg",
            Self::Imdb => "icons/imdb.svg",
            Self::Info => "icons/info.svg",
            Self::KeyRound => "icons/key-round.svg",
            Self::Languages => "icons/languages.svg",
            Self::Laptop => "icons/laptop.svg",
            Self::Layers => "icons/layers.svg",
            Self::ListMusic => "icons/list-music.svg",
            Self::ListVideo => "icons/list-video.svg",
            Self::Loader2 => "icons/loader2.svg",
            Self::Lock => "icons/lock.svg",
            Self::LogIn => "icons/log-in.svg",
            Self::LogOut => "icons/log-out.svg",
            Self::Maximize2 => "icons/maximize2.svg",
            Self::Minimize2 => "icons/minimize2.svg",
            Self::MoreVertical => "icons/more-vertical.svg",
            Self::Music => "icons/music.svg",
            Self::Pin => "icons/pin.svg",
            Self::PinOff => "icons/pin-off.svg",
            Self::Pip => "icons/pip.svg",
            Self::PipExit => "icons/pip-exit.svg",
            Self::Play => "icons/play.svg",
            Self::PlayFilled => "icons/play-filled.svg",
            Self::Plus => "icons/plus.svg",
            Self::Radio => "icons/radio.svg",
            Self::RefreshCw => "icons/refresh-cw.svg",
            Self::Repeat => "icons/repeat.svg",
            Self::RepeatOne => "icons/repeat-1.svg",
            Self::Rewind10 => "icons/rewind-10.svg",
            Self::RotateCcw => "icons/rotate-ccw.svg",
            Self::RotateCw => "icons/rotate-cw.svg",
            Self::RottenTomatoes => "icons/rotten-tomatoes.svg",
            Self::Search => "icons/search.svg",
            Self::Server => "icons/server.svg",
            Self::Settings => "icons/settings.svg",
            Self::ShieldCheck => "icons/shield-check.svg",
            Self::Shuffle => "icons/shuffle.svg",
            Self::SkipBack => "icons/skip-back.svg",
            Self::SkipForward => "icons/skip-forward.svg",
            Self::Smartphone => "icons/smartphone.svg",
            Self::Sparkles => "icons/sparkles.svg",
            Self::Square => "icons/square.svg",
            Self::SquareFilled => "icons/square-filled.svg",
            Self::Star => "icons/star.svg",
            Self::StarFilled => "icons/star-filled.svg",
            Self::Subtitles => "icons/subtitles.svg",
            Self::Trash2 => "icons/trash2.svg",
            Self::Tv => "icons/tv.svg",
            Self::Tv2 => "icons/tv2.svg",
            Self::User => "icons/user.svg",
            Self::Users => "icons/users.svg",
            Self::Video => "icons/video.svg",
            Self::Volume2 => "icons/volume2.svg",
            Self::VolumeX => "icons/volume-x.svg",
            Self::Wifi => "icons/wifi.svg",
            Self::Metacritic => "icons/metacritic.svg",
            Self::Youtube => "icons/youtube.svg",
            Self::WindowMaximize => "icons/window-maximize.svg",
            Self::WindowMinimize => "icons/window-minimize.svg",
            Self::WindowRestore => "icons/window-restore.svg",
            Self::X => "icons/x.svg",
        }
    }
}

pub fn icon(name: IconName, size_px: f32, color: Hsla) -> Svg {
    icon_px(name, px(size_px), color)
}

pub fn icon_px(name: IconName, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(name.asset_path())
        .size(size)
        .flex_shrink_0()
        .text_color(color)
}

/// Continuously rotating loader icon for indeterminate wait states.
pub fn spinner(id: impl Into<ElementId>, size_px: f32, color: Hsla) -> impl IntoElement {
    icon(IconName::Loader2, size_px, color).with_animation(
        id,
        Animation::new(Duration::from_millis(850)).repeat(),
        |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
    )
}

/// Full-color CrustyFin brand mark rendered from the embedded vector logo.
pub fn app_logo(size_px: f32) -> Img {
    img(ImageSource::Resource(Resource::Embedded("logo.svg".into())))
        .size(px(size_px))
        .flex_shrink_0()
}

pub fn app_wide_logo(width_px: f32, height_px: f32) -> Img {
    img(ImageSource::Resource(Resource::Embedded("WideLogo.png".into())))
        .w(px(width_px))
        .h(px(height_px))
        .flex_shrink_0()
}

pub fn startup_background() -> Img {
    img(ImageSource::Resource(Resource::Embedded(
        "startup-background.png".into(),
    )))
    .size_full()
}
