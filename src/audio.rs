use anyhow::{Context as _, Result};
use futures::channel::oneshot;
use gpui::AppContext;
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};
use std::{
    borrow::Cow,
    io::Cursor,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

use crate::assets::EmbeddedAssets;

const MENU_MUSIC_BPM: u64 = 85;
const MENU_MUSIC_SAMPLE_RATE: u32 = 48_000;
const MENU_MUSIC_CHANNELS: u16 = 2;
const BEATS_PER_BAR: u64 = 4;
const MENU_MUSIC_FADE_OUT: Duration = Duration::from_secs(2);

type AudioData = Cow<'static, [u8]>;
type AudioDecoder = Decoder<Cursor<AudioData>>;

static MENU_MUSIC_CONTROLLER: OnceLock<MenuMusicController> = OnceLock::new();

struct MenuMusicController {
    commands: Sender<MenuMusicCommand>,
}

enum MenuMusicCommand {
    Start(MenuMusicIntro, u8),
    SetVolume(u8),
    FadeOut,
    Stop(Option<oneshot::Sender<()>>),
}

#[derive(Clone, Copy)]
enum MenuMusicIntro {
    Startup,
    Menu,
}

struct FadeOut {
    started_at: Instant,
}

struct ActiveMenuMusic {
    _stream: OutputStream,
    sink: Sink,
    stop_requested: std::sync::Arc<AtomicBool>,
    stop_waiters: Vec<oneshot::Sender<()>>,
    restart_after_outro: bool,
    restart_intro: MenuMusicIntro,
    volume: f32,
    restart_volume_pct: u8,
    fade_out: Option<FadeOut>,
    restart_after_fade: bool,
}

pub fn play_startup_sound(volume_pct: u8) -> Result<()> {
    let sound = audio_asset("startup.wav")?.into_owned();

    std::thread::Builder::new()
        .name("startup-sound".into())
        .spawn(move || {
            if let Err(error) = play_sound(sound, volume_pct) {
                log::warn!("Could not play startup sound: {error:#}");
            }
        })
        .context("Could not start startup sound thread")?;
    Ok(())
}

pub fn start_menu_music(volume_pct: u8) -> Result<()> {
    menu_music_controller()?
        .commands
        .send(MenuMusicCommand::Start(
            MenuMusicIntro::Menu,
            volume_pct.min(100),
        ))
        .context("Menu music thread is unavailable")
}

pub fn start_startup_menu_music(volume_pct: u8) -> Result<()> {
    menu_music_controller()?
        .commands
        .send(MenuMusicCommand::Start(
            MenuMusicIntro::Startup,
            volume_pct.min(100),
        ))
        .context("Menu music thread is unavailable")
}

pub fn set_menu_music_volume(volume_pct: u8) -> Result<()> {
    if let Some(controller) = MENU_MUSIC_CONTROLLER.get() {
        controller
            .commands
            .send(MenuMusicCommand::SetVolume(volume_pct.min(100)))
            .context("Menu music thread is unavailable")?;
    }
    Ok(())
}

pub fn fade_out_menu_music() -> Result<()> {
    if let Some(controller) = MENU_MUSIC_CONTROLLER.get() {
        controller
            .commands
            .send(MenuMusicCommand::FadeOut)
            .context("Menu music thread is unavailable")?;
    }
    Ok(())
}

pub fn play_menu_music_outro() -> Result<()> {
    if let Some(controller) = MENU_MUSIC_CONTROLLER.get() {
        controller
            .commands
            .send(MenuMusicCommand::Stop(None))
            .context("Menu music thread is unavailable")?;
    }
    Ok(())
}

pub fn stop_menu_music_and_wait() -> oneshot::Receiver<()> {
    let (finished, wait) = oneshot::channel();
    let Some(controller) = MENU_MUSIC_CONTROLLER.get() else {
        let _ = finished.send(());
        return wait;
    };
    if let Err(error) = controller
        .commands
        .send(MenuMusicCommand::Stop(Some(finished)))
    {
        log::warn!("Could not request menu music outro: {error}");
    }
    wait
}

pub fn quit_after_menu_music(cx: &mut gpui::App) {
    let windows = cx.windows().to_vec();
    let keep_alive = open_shutdown_window(cx);
    for window in windows {
        if let Err(error) = window.update(cx, |_, window, _| window.remove_window()) {
            log::warn!("Could not close a window before the menu music outro: {error:#}");
        }
    }

    finish_menu_music_shutdown(cx, keep_alive);
}

pub fn close_window_and_finish_menu_music(window: &mut gpui::Window, cx: &mut gpui::App) {
    let keep_alive = open_shutdown_window(cx);
    window.remove_window();
    finish_menu_music_shutdown(cx, keep_alive);
}

fn finish_menu_music_shutdown(cx: &mut gpui::App, keep_alive: Option<gpui::AnyWindowHandle>) {
    let finished = stop_menu_music_and_wait();
    cx.spawn(async move |cx| {
        if finished.await.is_err() {
            log::warn!("Menu music ended before its shutdown signal was received");
        }
        if let Some(window) = keep_alive
            && let Err(error) = window.update(cx, |_, window, _| window.remove_window())
        {
            log::warn!("Could not close the audio keep-alive window: {error:#}");
        }
        if let Err(error) = cx.update(|cx| cx.quit()) {
            log::warn!("Could not quit the application after menu music: {error:#}");
        }
    })
    .detach();
}

pub fn quit_after_menu_music_async(cx: &mut gpui::AsyncApp) {
    if let Err(error) = cx.update(|cx| quit_after_menu_music(cx)) {
        log::warn!("Could not start menu music shutdown: {error:#}");
    }
}

fn open_shutdown_window(cx: &mut gpui::App) -> Option<gpui::AnyWindowHandle> {
    let options = gpui::WindowOptions {
        show: false,
        focus: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    match cx.open_window(options, |_, cx| cx.new(|_| ShutdownKeepAlive)) {
        Ok(window) => Some(window.into()),
        Err(error) => {
            log::error!("Could not keep the app alive for the menu music outro: {error:#}");
            None
        }
    }
}

struct ShutdownKeepAlive;

impl gpui::Render for ShutdownKeepAlive {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
    }
}

fn menu_music_controller() -> Result<&'static MenuMusicController> {
    if let Some(controller) = MENU_MUSIC_CONTROLLER.get() {
        return Ok(controller);
    }

    let (commands, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("menu-music".into())
        .spawn(move || menu_music_worker(receiver))
        .context("Could not start menu music thread")?;
    let _ = MENU_MUSIC_CONTROLLER.set(MenuMusicController { commands });
    MENU_MUSIC_CONTROLLER
        .get()
        .context("Menu music thread was not initialized")
}

fn menu_music_worker(commands: Receiver<MenuMusicCommand>) {
    let mut active: Option<ActiveMenuMusic> = None;
    loop {
        if let Some(music) = active.as_mut()
            && let Some(fade) = music.fade_out.as_ref()
        {
            let gain = fade_out_gain(fade.started_at.elapsed());
            music.sink.set_volume(music.volume * gain);
            if gain == 0.0 {
                let restart = music.restart_after_fade && music.stop_waiters.is_empty();
                let restart_intro = music.restart_intro;
                let restart_volume_pct = music.restart_volume_pct;
                if let Some(mut finished) = active.take() {
                    for waiter in finished.stop_waiters.drain(..) {
                        let _ = waiter.send(());
                    }
                }
                if restart {
                    active = start_menu_music_playback(restart_intro, restart_volume_pct);
                }
                continue;
            }
        }

        if active.as_ref().is_some_and(|music| music.sink.empty()) {
            if let Some(mut finished) = active.take() {
                let restart = finished.restart_after_outro && finished.stop_waiters.is_empty();
                let restart_intro = finished.restart_intro;
                let restart_volume_pct = finished.restart_volume_pct;
                for waiter in finished.stop_waiters.drain(..) {
                    let _ = waiter.send(());
                }
                drop(finished);
                if restart {
                    active = start_menu_music_playback(restart_intro, restart_volume_pct);
                }
            }
            continue;
        }

        let command = if active.is_some() {
            match commands.recv_timeout(Duration::from_millis(40)) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match commands.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            }
        };
        let Some(command) = command else {
            continue;
        };

        match command {
            MenuMusicCommand::Start(intro, volume_pct) => {
                if let Some(music) = active.as_mut() {
                    if music.fade_out.is_some() {
                        if music.stop_waiters.is_empty() {
                            music.restart_after_fade = true;
                            music.restart_intro = intro;
                            music.restart_volume_pct = volume_pct;
                        }
                    } else if music.stop_requested.load(Ordering::Acquire) {
                        if music.stop_waiters.is_empty() {
                            music.stop_requested.store(false, Ordering::Release);
                            music.restart_after_outro = false;
                            music.fade_out = Some(FadeOut {
                                started_at: Instant::now(),
                            });
                            music.restart_after_fade = true;
                            music.restart_intro = intro;
                            music.restart_volume_pct = volume_pct;
                        }
                    }
                } else {
                    active = start_menu_music_playback(intro, volume_pct);
                }
            }
            MenuMusicCommand::SetVolume(volume_pct) => {
                if let Some(music) = active.as_mut() {
                    music.volume = volume_gain(volume_pct);
                    music.restart_volume_pct = volume_pct;
                    let fade = music
                        .fade_out
                        .as_ref()
                        .map(|fade| fade_out_gain(fade.started_at.elapsed()))
                        .unwrap_or(1.0);
                    music.sink.set_volume(music.volume * fade);
                }
            }
            MenuMusicCommand::FadeOut => {
                if let Some(music) = active.as_mut()
                    && music.fade_out.is_none()
                    && music.stop_waiters.is_empty()
                {
                    music.stop_requested.store(false, Ordering::Release);
                    music.restart_after_outro = false;
                    music.fade_out = Some(FadeOut {
                        started_at: Instant::now(),
                    });
                    music.restart_after_fade = false;
                }
            }
            MenuMusicCommand::Stop(waiter) => {
                if let Some(music) = active.as_mut() {
                    if let Some(waiter) = waiter {
                        music.stop_waiters.push(waiter);
                    }
                    if music.fade_out.is_none() {
                        music.stop_requested.store(true, Ordering::Release);
                    }
                } else if let Some(waiter) = waiter {
                    let _ = waiter.send(());
                }
            }
        }
    }
}

fn start_menu_music_playback(intro: MenuMusicIntro, volume_pct: u8) -> Option<ActiveMenuMusic> {
    match build_menu_music_playback(intro, volume_pct) {
        Ok(music) => Some(music),
        Err(error) => {
            log::warn!("Could not start menu music: {error:#}");
            None
        }
    }
}

fn build_menu_music_playback(intro: MenuMusicIntro, volume_pct: u8) -> Result<ActiveMenuMusic> {
    let stop_requested = std::sync::Arc::new(AtomicBool::new(false));
    let source = MenuMusicSource::new(stop_requested.clone(), intro)?;
    let stream = OutputStreamBuilder::open_default_stream()
        .context("Could not open the default audio output")?;
    let sink = Sink::connect_new(stream.mixer());
    let volume = volume_gain(volume_pct);
    sink.set_volume(volume);
    sink.append(source);
    Ok(ActiveMenuMusic {
        _stream: stream,
        sink,
        stop_requested,
        stop_waiters: Vec::new(),
        restart_after_outro: false,
        restart_intro: intro,
        volume,
        restart_volume_pct: volume_pct,
        fade_out: None,
        restart_after_fade: false,
    })
}

fn volume_gain(volume_pct: u8) -> f32 {
    f32::from(volume_pct.min(100)) / 100.0
}

fn fade_out_gain(elapsed: Duration) -> f32 {
    (1.0 - elapsed.as_secs_f32() / MENU_MUSIC_FADE_OUT.as_secs_f32()).clamp(0.0, 1.0)
}

fn play_sound(sound: Vec<u8>, volume_pct: u8) -> Result<()> {
    let stream = OutputStreamBuilder::open_default_stream()
        .context("Could not open the default audio output")?;
    let sink = Sink::connect_new(stream.mixer());
    sink.set_volume(volume_gain(volume_pct));
    let source = Decoder::try_from(Cursor::new(sound)).context("Could not decode startup.wav")?;
    sink.append(source);
    sink.sleep_until_end();
    Ok(())
}

fn audio_asset(path: &str) -> Result<AudioData> {
    EmbeddedAssets::get(path)
        .with_context(|| format!("Missing embedded audio asset assets/{path}"))
        .map(|file| file.data)
}

fn decode_audio(data: &AudioData, name: &str) -> Result<AudioDecoder> {
    let decoder = Decoder::try_from(Cursor::new(data.clone()))
        .with_context(|| format!("Could not decode {name}"))?;
    anyhow::ensure!(
        decoder.channels() == MENU_MUSIC_CHANNELS
            && decoder.sample_rate() == MENU_MUSIC_SAMPLE_RATE,
        "{name} must be {}-channel audio at {} Hz",
        MENU_MUSIC_CHANNELS,
        MENU_MUSIC_SAMPLE_RATE
    );
    Ok(decoder)
}

fn loop_length_frames(duration: Duration) -> Result<usize> {
    let samples_per_minute = u128::from(MENU_MUSIC_SAMPLE_RATE) * 60;
    let total_frames =
        (duration.as_nanos() * u128::from(MENU_MUSIC_SAMPLE_RATE) + 500_000_000) / 1_000_000_000;
    let total_beats =
        (total_frames * u128::from(MENU_MUSIC_BPM) + samples_per_minute / 2) / samples_per_minute;
    let bars = (total_beats + u128::from(BEATS_PER_BAR / 2)) / u128::from(BEATS_PER_BAR);
    anyhow::ensure!(bars > 0, "loop.wav must contain at least one bar");

    let beats = bars * u128::from(BEATS_PER_BAR);
    let frames =
        (beats * samples_per_minute + u128::from(MENU_MUSIC_BPM / 2)) / u128::from(MENU_MUSIC_BPM);
    anyhow::ensure!(
        frames <= total_frames,
        "loop.wav is shorter than its nearest complete 4/4 bar"
    );
    anyhow::ensure!(
        total_frames - frames <= u128::from(MENU_MUSIC_SAMPLE_RATE / 2),
        "loop.wav must be exported close to a complete number of 4/4 bars at 85 BPM"
    );
    usize::try_from(frames).context("loop.wav is too long")
}

fn next_bar_frame(current_frame: usize) -> usize {
    let bar_numerator = u64::from(MENU_MUSIC_SAMPLE_RATE) * 60 * BEATS_PER_BAR;
    let current_frame = current_frame as u64;
    let bpm = MENU_MUSIC_BPM;
    let bar_index = current_frame * bpm / bar_numerator;
    let current_boundary = (bar_index * bar_numerator + bpm / 2) / bpm;
    let target_bar = if current_boundary < current_frame {
        bar_index + 1
    } else {
        bar_index
    };
    ((target_bar * bar_numerator + bpm / 2) / bpm) as usize
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MusicStage {
    Intro,
    Loop,
    Outro,
    Done,
}

struct MenuMusicSource {
    stage: MusicStage,
    intro: Option<AudioDecoder>,
    loop_data: AudioData,
    loop_decoder: AudioDecoder,
    outro: Option<AudioDecoder>,
    loop_frames: usize,
    loop_frame: usize,
    channel_in_frame: u16,
    outro_at_frame: Option<usize>,
    stop_requested: std::sync::Arc<AtomicBool>,
}

impl MenuMusicSource {
    fn new(stop_requested: std::sync::Arc<AtomicBool>, intro: MenuMusicIntro) -> Result<Self> {
        let intro_name = match intro {
            MenuMusicIntro::Startup => "startup_intro.wav",
            MenuMusicIntro::Menu => "intro.wav",
        };
        let intro_data = audio_asset(intro_name)?;
        let loop_data = audio_asset("loop.wav")?;
        let outro_data = audio_asset("outro.wav")?;
        let intro = decode_audio(&intro_data, intro_name)?;
        let loop_decoder = decode_audio(&loop_data, "loop.wav")?;
        let outro = decode_audio(&outro_data, "outro.wav")?;
        let duration = loop_decoder
            .total_duration()
            .context("Could not determine loop.wav duration")?;
        let loop_frames = loop_length_frames(duration)?;

        Ok(Self {
            stage: MusicStage::Intro,
            intro: Some(intro),
            loop_data,
            loop_decoder,
            outro: Some(outro),
            loop_frames,
            loop_frame: 0,
            channel_in_frame: 0,
            outro_at_frame: None,
            stop_requested,
        })
    }

    fn restart_loop(&mut self) -> bool {
        match decode_audio(&self.loop_data, "loop.wav") {
            Ok(decoder) => {
                self.loop_decoder = decoder;
                true
            }
            Err(error) => {
                log::error!("Could not restart loop.wav: {error:#}");
                false
            }
        }
    }
}

impl Iterator for MenuMusicSource {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            match self.stage {
                MusicStage::Intro => {
                    if let Some(sample) = self.intro.as_mut().and_then(Iterator::next) {
                        return Some(sample);
                    }
                    self.intro = None;
                    self.stage = MusicStage::Loop;
                }
                MusicStage::Loop => {
                    if self.channel_in_frame == 0 {
                        if self.stop_requested.load(Ordering::Acquire)
                            && self.outro_at_frame.is_none()
                        {
                            self.outro_at_frame = Some(next_bar_frame(self.loop_frame));
                        }
                        if self
                            .outro_at_frame
                            .is_some_and(|frame| self.loop_frame >= frame)
                        {
                            self.stage = MusicStage::Outro;
                            continue;
                        }
                        if self.loop_frame >= self.loop_frames {
                            if !self.restart_loop() {
                                self.stage = MusicStage::Done;
                                return None;
                            }
                            self.loop_frame = 0;
                            self.outro_at_frame = None;
                            continue;
                        }
                    }

                    if let Some(sample) = self.loop_decoder.next() {
                        self.channel_in_frame += 1;
                        if self.channel_in_frame == MENU_MUSIC_CHANNELS {
                            self.channel_in_frame = 0;
                            self.loop_frame += 1;
                        }
                        return Some(sample);
                    }

                    log::error!("loop.wav ended before its beat-aligned loop point");
                    if !self.restart_loop() {
                        self.stage = MusicStage::Done;
                        return None;
                    }
                    self.loop_frame = 0;
                    self.channel_in_frame = 0;
                    self.outro_at_frame = None;
                }
                MusicStage::Outro => {
                    if let Some(sample) = self.outro.as_mut().and_then(Iterator::next) {
                        return Some(sample);
                    }
                    self.outro = None;
                    self.stage = MusicStage::Done;
                    return None;
                }
                MusicStage::Done => return None,
            }
        }
    }
}

impl Source for MenuMusicSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        MENU_MUSIC_CHANNELS
    }

    fn sample_rate(&self) -> u32 {
        MENU_MUSIC_SAMPLE_RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_startup_sound_is_a_decodable_wave_file() {
        let sound = audio_asset("startup.wav").unwrap();
        let decoder = Decoder::try_from(Cursor::new(sound)).expect("startup.wav must decode");
        assert!(decoder.total_duration().is_some());
    }

    #[test]
    fn menu_music_tracks_have_the_expected_format_and_loop_length() {
        for name in ["startup_intro.wav", "intro.wav", "loop.wav", "outro.wav"] {
            let data = audio_asset(name).unwrap();
            let decoder = decode_audio(&data, name).unwrap();
            assert!(decoder.total_duration().is_some());
            if name == "loop.wav" {
                assert_eq!(
                    loop_length_frames(decoder.total_duration().unwrap()).unwrap(),
                    8_673_882
                );
            }
        }
    }

    #[test]
    fn outro_starts_at_the_next_four_four_bar_boundary() {
        assert_eq!(next_bar_frame(1), 135_529);
        assert_eq!(next_bar_frame(135_529), 135_529);
        assert_eq!(next_bar_frame(135_530), 271_059);
    }

    #[test]
    fn menu_music_fades_out_over_two_seconds() {
        assert_eq!(fade_out_gain(Duration::ZERO), 1.0);
        assert!((fade_out_gain(Duration::from_secs(1)) - 0.5).abs() < f32::EPSILON);
        assert_eq!(fade_out_gain(MENU_MUSIC_FADE_OUT), 0.0);
        assert_eq!(fade_out_gain(Duration::from_secs(3)), 0.0);
    }

    #[test]
    fn music_volume_percent_maps_to_rodio_gain() {
        assert_eq!(volume_gain(0), 0.0);
        assert_eq!(volume_gain(75), 0.75);
        assert_eq!(volume_gain(100), 1.0);
        assert_eq!(volume_gain(120), 1.0);
    }
}
