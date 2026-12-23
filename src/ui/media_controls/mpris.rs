//! MPRIS (the Media Player Remote Interfacing Specification) on the session bus: what GNOME's and
//! KDE Plasma's media controls, the media keys, KDE Connect and `playerctl` talk to.
//!
//! A thread of its own owns the bus connection, so the UI never waits on D-Bus. The UI loop sends
//! it what is playing; it keeps that where the bus's handlers read it, and tells listeners what
//! changed. The bus name is held only while something plays, so CrustyFin doesn't sit in the
//! desktop's media controls with nothing to show.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use futures::channel::mpsc::UnboundedSender;
use gpui::Window;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::interface;
use zbus::names::InterfaceName;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::{MediaCommand, MediaKind, NowPlaying, timeline_is_off};

/// The picture goes to a file: not every desktop fetches a web address, and the address may carry
/// the server's access key, which every program on the bus could read.
pub const FETCHES_ARTWORK: bool = true;

const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
const BUS_NAME: &str = "org.mpris.MediaPlayer2.crustyfin";
/// The launcher's name without `.desktop`, from packaging/linux.
const DESKTOP_ENTRY: &str = "com.crustyfin.desktop";
/// The speeds the player offers.
const MINIMUM_RATE: f64 = 0.75;
const MAXIMUM_RATE: f64 = 2.0;
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

enum Update {
    Show(Option<NowPlaying>),
    Artwork { url: String, bytes: Vec<u8> },
}

pub struct Controls {
    updates: Sender<Update>,
}

impl Controls {
    pub fn new(_window: &Window, commands: UnboundedSender<MediaCommand>) -> Result<Self, String> {
        Self::start(None, commands)
    }

    /// Starts the thread that serves MPRIS on the session bus, or on the bus at `address`.
    fn start(
        address: Option<String>,
        commands: UnboundedSender<MediaCommand>,
    ) -> Result<Self, String> {
        let (updates, received) = channel();
        std::thread::Builder::new()
            .name("media-controls".into())
            .spawn(
                move || match Service::connect(address.as_deref(), commands) {
                    Ok(service) => service.run(received),
                    Err(err) => log::warn!("media controls unavailable: {err}"),
                },
            )
            .map_err(|err| err.to_string())?;
        Ok(Self { updates })
    }

    /// Brings the bus up to date with what is playing, or takes CrustyFin off it.
    pub fn show(&mut self, now: Option<&NowPlaying>) {
        let _ = self.updates.send(Update::Show(now.cloned()));
    }

    /// Takes the picture downloaded for an artwork address.
    pub fn set_artwork(&mut self, url: &str, bytes: Vec<u8>) {
        let _ = self.updates.send(Update::Artwork {
            url: url.to_string(),
            bytes,
        });
    }
}

/// What the bus's handlers answer from.
#[derive(Default)]
struct State {
    now: Option<NowPlaying>,
    /// When `now`'s position was true.
    measured_at: Option<Instant>,
    /// A `file://` address of the picture for `now`.
    art_url: Option<String>,
}

impl State {
    fn position_us(&self) -> i64 {
        let Some(now) = self.now.as_ref() else {
            return 0;
        };
        let elapsed = match self.measured_at {
            Some(at) if now.playing => at.elapsed().as_secs_f64() * now.speed.max(0.0),
            _ => 0.0,
        };
        let mut secs = now.position_secs + elapsed;
        if now.duration_secs > 0.0 {
            secs = secs.min(now.duration_secs);
        }
        micros(secs)
    }

    fn length_us(&self) -> Option<i64> {
        let now = self.now.as_ref()?;
        (now.duration_secs > 0.0).then(|| micros(now.duration_secs))
    }

    fn track_id(&self) -> OwnedObjectPath {
        let path = self.now.as_ref().map_or_else(
            || NO_TRACK.to_string(),
            |now| track_path(&now.display.item_id),
        );
        OwnedObjectPath::try_from(path)
            .unwrap_or_else(|_| OwnedObjectPath::try_from(NO_TRACK).expect("a valid object path"))
    }

    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let mut map = HashMap::new();
        map.insert("mpris:trackid".to_string(), owned(self.track_id().into()));
        let Some(now) = self.now.as_ref() else {
            return map;
        };
        let display = &now.display;
        map.insert("xesam:title".into(), owned(display.title.clone().into()));
        if !display.subtitle.is_empty() {
            map.insert(
                "xesam:artist".into(),
                owned(vec![display.subtitle.clone()].into()),
            );
        }
        if display.kind == MediaKind::Music {
            if !display.album.is_empty() {
                map.insert("xesam:album".into(), owned(display.album.clone().into()));
            }
            if !display.album_artist.is_empty() {
                map.insert(
                    "xesam:albumArtist".into(),
                    owned(vec![display.album_artist.clone()].into()),
                );
            }
        }
        if let Some(length) = self.length_us() {
            map.insert("mpris:length".into(), owned(length.into()));
        }
        if let Some(art) = self.art_url.as_ref() {
            map.insert("mpris:artUrl".into(), owned(art.clone().into()));
        }
        map
    }
}

fn micros(secs: f64) -> i64 {
    (secs.max(0.0) * 1_000_000.0).round() as i64
}

fn owned(value: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(value).expect("plain values hold no file descriptors")
}

/// A track's object path: MPRIS wants one per track, and only letters, digits and `_` fit in it.
fn track_path(item_id: &str) -> String {
    let id: String = item_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if id.is_empty() {
        NO_TRACK.to_string()
    } else {
        format!("/com/crustyfin/track/i{id}")
    }
}

struct Shared {
    state: Mutex<State>,
    commands: UnboundedSender<MediaCommand>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn send(&self, command: MediaCommand) {
        let _ = self.commands.unbounded_send(command);
    }

    fn playing_something(&self) -> bool {
        self.state().now.is_some()
    }
}

/// `org.mpris.MediaPlayer2`: the app itself.
struct Root(Arc<Shared>);

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        self.0.send(MediaCommand::Raise);
    }

    fn quit(&self) {}

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn identity(&self) -> String {
        "Jadua Media Client".into()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn desktop_entry(&self) -> String {
        DESKTOP_ENTRY.into()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// `org.mpris.MediaPlayer2.Player`: what plays, and its buttons.
struct Player(Arc<Shared>);

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        if self.can_go_next() {
            self.0.send(MediaCommand::Next);
        }
    }

    fn previous(&self) {
        if self.0.playing_something() {
            self.0.send(MediaCommand::Previous);
        }
    }

    fn pause(&self) {
        if self.0.playing_something() {
            self.0.send(MediaCommand::Pause);
        }
    }

    fn play_pause(&self) {
        if self.0.playing_something() {
            self.0.send(MediaCommand::PlayPause);
        }
    }

    fn stop(&self) {
        if self.0.playing_something() {
            self.0.send(MediaCommand::Stop);
        }
    }

    fn play(&self) {
        if self.0.playing_something() {
            self.0.send(MediaCommand::Play);
        }
    }

    /// Moves by `offset` microseconds, staying within the track.
    fn seek(&self, offset: i64) {
        let (position, length) = {
            let state = self.0.state();
            if state.now.is_none() {
                return;
            }
            (state.position_us(), state.length_us())
        };
        let mut to = position.saturating_add(offset).max(0);
        if let Some(length) = length {
            to = to.min(length);
        }
        self.0.send(MediaCommand::SeekTo(to as f64 / 1_000_000.0));
    }

    /// Goes to `position` microseconds into `track_id`, if that is still what plays.
    fn set_position(&self, track_id: OwnedObjectPath, position: i64) {
        let length = {
            let state = self.0.state();
            if state.now.is_none() || track_id != state.track_id() {
                return;
            }
            state.length_us()
        };
        if position < 0 || length.is_some_and(|length| position > length) {
            return;
        }
        self.0
            .send(MediaCommand::SeekTo(position as f64 / 1_000_000.0));
    }

    fn open_uri(&self, _uri: String) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NotSupported(
            "Jadua Media Client plays from its own library".into(),
        ))
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        match self.0.state().now.as_ref() {
            Some(now) if now.playing => "Playing",
            Some(_) => "Paused",
            None => "Stopped",
        }
        .into()
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.0
            .state()
            .now
            .as_ref()
            .map_or(1.0, |now| now.speed.clamp(MINIMUM_RATE, MAXIMUM_RATE))
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.0.state().metadata()
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.0
            .state()
            .now
            .as_ref()
            .map_or(0.0, |now| (now.volume / 100.0).clamp(0.0, 1.0))
    }

    #[zbus(property)]
    fn set_volume(&self, volume: f64) {
        if volume.is_finite() && self.0.playing_something() {
            self.0
                .send(MediaCommand::SetVolume(volume.clamp(0.0, 1.0) * 100.0));
        }
    }

    /// Asked for when wanted: listeners move it along by `Rate` themselves, and `Seeked` says when
    /// it jumps.
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.0.state().position_us()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn minimum_rate(&self) -> f64 {
        MINIMUM_RATE
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn maximum_rate(&self) -> f64 {
        MAXIMUM_RATE
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.0.state().now.as_ref().is_some_and(|now| now.can_next)
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.0.playing_something()
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.0.playing_something()
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.0.playing_something()
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.0.state().length_us().is_some()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}

/// Everything listeners must hear about when something starts or stops playing.
const ALL_CHANGING: [&str; 9] = [
    "PlaybackStatus",
    "Metadata",
    "Rate",
    "Volume",
    "CanGoNext",
    "CanGoPrevious",
    "CanPlay",
    "CanPause",
    "CanSeek",
];

/// The thread's side: the connection, and what listeners were last told.
struct Service {
    connection: Connection,
    shared: Arc<Shared>,
    /// The bus name held while something plays.
    name: Option<String>,
    /// What listeners were last told.
    told: Option<NowPlaying>,
    /// The timeline listeners run their clocks from, and when it was given.
    timeline: Option<(NowPlaying, Instant)>,
    /// The picture fetched for an artwork address.
    artwork: Option<(String, Vec<u8>)>,
    /// The file the picture for what plays went to.
    art_file: Option<PathBuf>,
}

impl Service {
    fn connect(
        address: Option<&str>,
        commands: UnboundedSender<MediaCommand>,
    ) -> zbus::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            commands,
        });
        let builder = match address {
            Some(address) => Builder::address(address)?,
            None => Builder::session()?,
        };
        let connection = builder
            .serve_at(OBJECT_PATH, Root(shared.clone()))?
            .serve_at(OBJECT_PATH, Player(shared.clone()))?
            .build()?;
        Ok(Self {
            connection,
            shared,
            name: None,
            told: None,
            timeline: None,
            artwork: None,
            art_file: None,
        })
    }

    /// Serves until the UI's side goes away, then leaves the bus.
    fn run(mut self, updates: Receiver<Update>) {
        while let Ok(update) = updates.recv() {
            let result = match update {
                Update::Show(now) => self.show(now),
                Update::Artwork { url, bytes } => self.take_artwork(url, bytes),
            };
            if let Err(err) = result {
                log::warn!("media controls update failed: {err}");
                // Tell everything again next time rather than trust what was sent.
                self.told = None;
            }
        }
        let _ = self.show(None);
    }

    fn show(&mut self, now: Option<NowPlaying>) -> zbus::Result<()> {
        let Some(now) = now else {
            return self.clear();
        };
        let new_item = self
            .told
            .as_ref()
            .is_none_or(|told| told.display != now.display);
        if new_item {
            self.remove_art_file();
        }
        {
            let mut state = self.shared.state();
            state.now = Some(now.clone());
            state.measured_at = Some(Instant::now());
        }
        if new_item {
            self.place_art_file();
        }
        if self.name.is_none() {
            self.take_name()?;
            self.told = None;
        }

        let Some(told) = self.told.take() else {
            // Listeners read everything afresh when the name appears.
            self.emit_changed(&ALL_CHANGING)?;
            self.timeline = Some((now.clone(), Instant::now()));
            self.told = Some(now);
            return Ok(());
        };
        let mut changed = Vec::new();
        if new_item || (now.duration_secs - told.duration_secs).abs() > 1.0 {
            changed.extend(["Metadata", "CanSeek"]);
        }
        if told.playing != now.playing {
            changed.push("PlaybackStatus");
        }
        if told.speed != now.speed {
            changed.push("Rate");
        }
        if told.can_next != now.can_next {
            changed.push("CanGoNext");
        }
        if told.volume != now.volume {
            changed.push("Volume");
        }
        self.emit_changed(&changed)?;

        let jumped = match self.timeline.as_ref() {
            Some((from, at)) if !new_item && from.playing == now.playing => {
                timeline_is_off(from, &now, at.elapsed().as_secs_f64())
            }
            _ => true,
        };
        if jumped {
            // A new item or a pause or resume makes listeners read the position afresh.
            if !new_item && told.playing == now.playing {
                self.emit_seeked()?;
            }
            self.timeline = Some((now.clone(), Instant::now()));
        }
        self.told = Some(now);
        Ok(())
    }

    /// Nothing plays any more: listeners hear it has stopped, then CrustyFin leaves the bus.
    fn clear(&mut self) -> zbus::Result<()> {
        if self.name.is_none() && self.shared.state().now.is_none() {
            return Ok(());
        }
        {
            let mut state = self.shared.state();
            state.now = None;
            state.measured_at = None;
        }
        self.remove_art_file();
        let told = self.emit_changed(&ALL_CHANGING);
        self.told = None;
        self.timeline = None;
        self.release_name();
        told
    }

    fn take_artwork(&mut self, url: String, bytes: Vec<u8>) -> zbus::Result<()> {
        self.artwork = Some((url, bytes));
        if self.art_file.is_none() && self.place_art_file() {
            self.emit_changed(&["Metadata"])?;
        }
        Ok(())
    }

    /// Writes the fetched picture to a file if it belongs to what plays. Says whether it did.
    fn place_art_file(&mut self) -> bool {
        let wanted = self
            .shared
            .state()
            .now
            .as_ref()
            .and_then(|now| now.display.artwork_url.clone());
        let Some((url, bytes)) = self.artwork.as_ref() else {
            return false;
        };
        if wanted.as_deref() != Some(url.as_str()) {
            return false;
        }
        let dir = art_dir();
        let path = dir.join(format!("{}.{}", short_hash(url), picture_extension(bytes)));
        if let Err(err) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, bytes)) {
            log::debug!("media controls artwork: {err}");
            return false;
        }
        let Ok(file_url) = url::Url::from_file_path(&path) else {
            let _ = std::fs::remove_file(&path);
            return false;
        };
        self.shared.state().art_url = Some(file_url.into());
        self.art_file = Some(path);
        true
    }

    fn remove_art_file(&mut self) {
        if let Some(path) = self.art_file.take() {
            let _ = std::fs::remove_file(path);
        }
        self.shared.state().art_url = None;
    }

    /// Takes the bus name, or one for this copy of CrustyFin when another copy has it.
    fn take_name(&mut self) -> zbus::Result<()> {
        let instance = format!("{BUS_NAME}.instance{}", std::process::id());
        for name in [BUS_NAME.to_string(), instance] {
            let reply = self
                .connection
                .request_name_with_flags(name.as_str(), RequestNameFlags::DoNotQueue.into());
            match reply {
                Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {
                    self.name = Some(name);
                    return Ok(());
                }
                Ok(_) | Err(zbus::Error::NameTaken) => continue,
                Err(err) => return Err(err),
            }
        }
        Err(zbus::Error::NameTaken)
    }

    fn release_name(&mut self) {
        if let Some(name) = self.name.take() {
            let _ = self.connection.release_name(name.as_str());
        }
    }

    /// Tells listeners the new values of `properties`, all in one signal.
    fn emit_changed(&self, properties: &[&str]) -> zbus::Result<()> {
        if self.name.is_none() || properties.is_empty() {
            return Ok(());
        }
        let player = self
            .connection
            .object_server()
            .interface::<_, Player>(OBJECT_PATH)?;
        let mut changed: HashMap<&str, Value<'_>> = HashMap::new();
        {
            let player = player.get();
            for &property in properties {
                let value = match property {
                    "PlaybackStatus" => Value::from(player.playback_status()),
                    "Metadata" => Value::from(player.metadata()),
                    "Rate" => Value::from(player.rate()),
                    "Volume" => Value::from(player.volume()),
                    "CanGoNext" => Value::from(player.can_go_next()),
                    "CanGoPrevious" => Value::from(player.can_go_previous()),
                    "CanPlay" => Value::from(player.can_play()),
                    "CanPause" => Value::from(player.can_pause()),
                    "CanSeek" => Value::from(player.can_seek()),
                    other => {
                        log::debug!("media controls: no change signal for {other}");
                        continue;
                    }
                };
                changed.insert(property, value);
            }
        }
        zbus::block_on(zbus::fdo::Properties::properties_changed(
            player.signal_emitter(),
            InterfaceName::from_static_str_unchecked(PLAYER_INTERFACE),
            changed,
            Cow::Borrowed(&[]),
        ))
    }

    fn emit_seeked(&self) -> zbus::Result<()> {
        if self.name.is_none() {
            return Ok(());
        }
        let player = self
            .connection
            .object_server()
            .interface::<_, Player>(OBJECT_PATH)?;
        let position = self.shared.state().position_us();
        zbus::block_on(Player::seeked(player.signal_emitter(), position))
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.remove_art_file();
        let _ = std::fs::remove_dir(art_dir());
    }
}

/// Where artwork files go: the user's runtime folder, else the temporary folder, in a folder for
/// this copy of CrustyFin.
fn art_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    base.join(format!("crustyfin-media-{}", std::process::id()))
}

fn short_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The file extension for a picture's bytes, for desktops that go by it.
fn picture_extension(bytes: &[u8]) -> &'static str {
    match bytes {
        [0xFF, 0xD8, ..] => "jpg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "webp",
        [b'G', b'I', b'F', ..] => "gif",
        _ => "img",
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use zbus::MatchRule;
    use zbus::blocking::MessageIterator;
    use zbus::blocking::fdo::DBusProxy;
    use zbus::message::Type as MessageType;
    use zbus::names::BusName;

    use super::*;
    use crate::ui::media_controls::Display;

    const ART_URL: &str = "http://server/Items/ep1/Images/Primary";

    /// A bus of the test's own, so it neither needs nor touches the desktop's session bus.
    struct PrivateBus {
        daemon: Child,
        address: String,
    }

    impl PrivateBus {
        fn start() -> Option<Self> {
            let mut daemon = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let mut line = String::new();
            let read = daemon
                .stdout
                .take()
                .map(|out| BufReader::new(out).read_line(&mut line));
            let address = line.trim().to_string();
            if !matches!(read, Some(Ok(_))) || address.is_empty() {
                let _ = daemon.kill();
                let _ = daemon.wait();
                return None;
            }
            Some(Self { daemon, address })
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    fn episode(playing: bool, position_secs: f64) -> NowPlaying {
        NowPlaying {
            display: Display {
                kind: MediaKind::Video,
                item_id: "4f1a6c0e9b2d".into(),
                title: "Pilot".into(),
                subtitle: "The Show · S1 E2".into(),
                album: String::new(),
                album_artist: String::new(),
                artwork_url: Some(ART_URL.into()),
            },
            playing,
            can_next: true,
            position_secs,
            duration_secs: 1200.0,
            speed: 1.0,
            volume: 40.0,
        }
    }

    fn eventually<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(value) = check() {
                return value;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn property(client: &Connection, interface: &str, name: &str) -> Option<OwnedValue> {
        let reply = client
            .call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(interface, name),
            )
            .ok()?;
        reply.body().deserialize::<OwnedValue>().ok()
    }

    fn player<T: TryFrom<OwnedValue>>(client: &Connection, name: &str) -> Option<T> {
        T::try_from(property(client, PLAYER_INTERFACE, name)?).ok()
    }

    fn root_text(client: &Connection, name: &str) -> Option<String> {
        String::try_from(property(client, "org.mpris.MediaPlayer2", name)?).ok()
    }

    fn call<B>(client: &Connection, interface: &str, method: &str, body: &B)
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        client
            .call_method(Some(BUS_NAME), OBJECT_PATH, Some(interface), method, body)
            .unwrap_or_else(|err| panic!("{method} failed: {err}"));
    }

    fn next_command(commands: &mut UnboundedReceiver<MediaCommand>) -> MediaCommand {
        eventually("a command", || commands.try_recv().ok())
    }

    fn no_command(commands: &mut UnboundedReceiver<MediaCommand>) {
        std::thread::sleep(Duration::from_millis(150));
        assert!(
            commands.try_recv().is_err(),
            "an unexpected command was sent"
        );
    }

    fn metadata(client: &Connection) -> HashMap<String, OwnedValue> {
        player::<HashMap<String, OwnedValue>>(client, "Metadata").expect("metadata")
    }

    fn meta<T: TryFrom<OwnedValue>>(map: &HashMap<String, OwnedValue>, key: &str) -> Option<T> {
        T::try_from(map.get(key)?.try_clone().ok()?).ok()
    }

    /// The signals from CrustyFin's object, as "PropertiesChanged:A,B" or "Seeked".
    fn signals(client: &Connection) -> std::sync::mpsc::Receiver<String> {
        let rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .path(OBJECT_PATH)
            .expect("path")
            .build();
        let iterator = MessageIterator::for_match_rule(rule, client, Some(64)).expect("match rule");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for message in iterator.flatten() {
                let header = message.header();
                let member = header.member().map(|m| m.to_string()).unwrap_or_default();
                let signal = if member == "PropertiesChanged" {
                    let names = message
                        .body()
                        .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                        .map(|(_, changed, _)| {
                            let mut names: Vec<_> = changed.into_keys().collect();
                            names.sort();
                            names.join(",")
                        })
                        .unwrap_or_default();
                    format!("{member}:{names}")
                } else {
                    member
                };
                if tx.send(signal).is_err() {
                    break;
                }
            }
        });
        rx
    }

    fn wait_for_signal(signals: &std::sync::mpsc::Receiver<String>, wanted: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            if let Ok(signal) = signals.recv_timeout(Duration::from_millis(50)) {
                if wanted(&signal) {
                    return;
                }
                seen.push(signal);
            }
        }
        panic!("the signal never came; saw {seen:?}");
    }

    #[test]
    fn mpris_shows_what_plays_and_carries_out_its_buttons() {
        let Some(bus) = PrivateBus::start() else {
            eprintln!("SKIPPED: no dbus-daemon to run a private bus");
            return;
        };
        let (sender, mut commands) = unbounded();
        let mut controls = Controls::start(Some(bus.address.clone()), sender).expect("started");
        let client = Builder::address(bus.address.as_str())
            .expect("address")
            .build()
            .expect("client connection");
        let dbus = DBusProxy::new(&client).expect("bus proxy");
        let name = BusName::try_from(BUS_NAME).expect("bus name");
        let on_bus = || dbus.name_has_owner(name.clone()).unwrap_or(false);

        // Nothing plays: CrustyFin stays off the bus.
        controls.show(None);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!on_bus());

        // A video plays: everything is there.
        controls.show(Some(&episode(true, 100.0)));
        eventually("the bus name", || on_bus().then_some(()));
        let signals = signals(&client);
        assert_eq!(
            root_text(&client, "Identity").as_deref(),
            Some("Jadua Media Client")
        );
        assert_eq!(
            root_text(&client, "DesktopEntry").as_deref(),
            Some(DESKTOP_ENTRY)
        );
        assert_eq!(
            player::<String>(&client, "PlaybackStatus").as_deref(),
            Some("Playing")
        );
        assert_eq!(player::<bool>(&client, "CanGoNext"), Some(true));
        assert_eq!(player::<bool>(&client, "CanSeek"), Some(true));
        assert_eq!(player::<f64>(&client, "Volume"), Some(0.4));
        let position = player::<i64>(&client, "Position").expect("position");
        assert!(
            (100_000_000..102_000_000).contains(&position),
            "position {position}"
        );
        let info = metadata(&client);
        assert_eq!(
            meta::<String>(&info, "xesam:title").as_deref(),
            Some("Pilot")
        );
        assert_eq!(
            meta::<Vec<String>>(&info, "xesam:artist"),
            Some(vec!["The Show · S1 E2".to_string()])
        );
        assert_eq!(meta::<i64>(&info, "mpris:length"), Some(1_200_000_000));
        assert_eq!(
            meta::<String>(&info, "xesam:album"),
            None,
            "a video has no album"
        );
        let track_id = meta::<OwnedObjectPath>(&info, "mpris:trackid").expect("a track id");
        assert_eq!(track_id.as_str(), "/com/crustyfin/track/i4f1a6c0e9b2d");
        assert_eq!(
            meta::<String>(&info, "mpris:artUrl"),
            None,
            "no picture yet"
        );

        // The buttons.
        call(&client, PLAYER_INTERFACE, "PlayPause", &());
        assert_eq!(next_command(&mut commands), MediaCommand::PlayPause);
        call(&client, PLAYER_INTERFACE, "Next", &());
        assert_eq!(next_command(&mut commands), MediaCommand::Next);
        call(&client, PLAYER_INTERFACE, "Seek", &(10_000_000i64,));
        match next_command(&mut commands) {
            MediaCommand::SeekTo(secs) => {
                assert!((110.0..112.0).contains(&secs), "seek to {secs}")
            }
            other => panic!("expected a seek, got {other:?}"),
        }
        call(&client, PLAYER_INTERFACE, "Seek", &(-500_000_000i64,));
        assert_eq!(next_command(&mut commands), MediaCommand::SeekTo(0.0));
        // Another track's position is ignored; this one's is taken.
        let other = OwnedObjectPath::try_from("/com/crustyfin/track/iother").expect("path");
        call(
            &client,
            PLAYER_INTERFACE,
            "SetPosition",
            &(other, 5_000_000i64),
        );
        no_command(&mut commands);
        call(
            &client,
            PLAYER_INTERFACE,
            "SetPosition",
            &(track_id.clone(), 5_000_000i64),
        );
        assert_eq!(next_command(&mut commands), MediaCommand::SeekTo(5.0));
        call(
            &client,
            "org.freedesktop.DBus.Properties",
            "Set",
            &(PLAYER_INTERFACE, "Volume", Value::from(0.25f64)),
        );
        assert_eq!(next_command(&mut commands), MediaCommand::SetVolume(25.0));
        call(&client, "org.mpris.MediaPlayer2", "Raise", &());
        assert_eq!(next_command(&mut commands), MediaCommand::Raise);
        call(&client, PLAYER_INTERFACE, "Stop", &());
        assert_eq!(next_command(&mut commands), MediaCommand::Stop);
        assert!(
            client
                .call_method(
                    Some(BUS_NAME),
                    OBJECT_PATH,
                    Some(PLAYER_INTERFACE),
                    "OpenUri",
                    &("file:///x",),
                )
                .is_err(),
            "opening an address is not offered"
        );

        // The picture arrives: it goes to a file the desktop can read.
        let picture = vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];
        controls.set_artwork(ART_URL, picture.clone());
        let art = eventually("the artwork", || {
            meta::<String>(&metadata(&client), "mpris:artUrl")
        });
        let path = url::Url::parse(&art)
            .expect("a URL")
            .to_file_path()
            .expect("a file URL");
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("jpg"));
        assert_eq!(std::fs::read(&path).expect("the artwork file"), picture);
        wait_for_signal(&signals, |s| {
            s.starts_with("PropertiesChanged:") && s.contains("Metadata")
        });

        // No next episode: listeners hear of it, and Next does nothing.
        let mut last_one = episode(true, 101.0);
        last_one.can_next = false;
        controls.show(Some(&last_one));
        wait_for_signal(&signals, |s| s == "PropertiesChanged:CanGoNext");
        call(&client, PLAYER_INTERFACE, "Next", &());
        no_command(&mut commands);

        // Paused: listeners hear of it.
        controls.show(Some(&episode(false, 101.5)));
        wait_for_signal(&signals, |s| {
            s.starts_with("PropertiesChanged:") && s.contains("PlaybackStatus")
        });
        assert_eq!(
            player::<String>(&client, "PlaybackStatus").as_deref(),
            Some("Paused")
        );

        // A seek while paused is a jump listeners must be told of.
        controls.show(Some(&episode(false, 600.0)));
        wait_for_signal(&signals, |s| s == "Seeked");
        assert_eq!(player::<i64>(&client, "Position"), Some(600_000_000));

        // Nothing plays any more: off the bus, and the picture's file is gone.
        controls.show(None);
        eventually("the bus name to go", || (!on_bus()).then_some(()));
        assert!(!path.exists(), "artwork file left behind");
        drop(controls);
        drop(bus);
    }

    #[test]
    fn track_paths_hold_only_what_dbus_allows() {
        assert_eq!(track_path("a1b2-c3"), "/com/crustyfin/track/ia1b2_c3");
        assert_eq!(track_path(""), NO_TRACK);
        assert!(OwnedObjectPath::try_from(track_path("ü/.x")).is_ok());
    }

    #[test]
    fn pictures_get_the_extension_of_their_kind() {
        assert_eq!(picture_extension(&[0xFF, 0xD8, 0xFF]), "jpg");
        assert_eq!(picture_extension(b"\x89PNG\r\n"), "png");
        assert_eq!(picture_extension(b"RIFF\0\0\0\0WEBPVP8 "), "webp");
        assert_eq!(picture_extension(b"nope"), "img");
    }
}
