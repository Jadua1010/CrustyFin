use anyhow::{Context as _, Result};
use futures::{SinkExt, StreamExt};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, protocol::Message};

use super::{
    jellyfin::JellyfinService,
    models::JellyfinSession,
    normalizer::{client_device_id, normalize_server_url},
};

#[derive(Debug, Clone, PartialEq)]
pub enum RemotePlaystateCommand {
    Pause,
    Unpause,
    PlayPause,
    Stop,
    Seek,
    Rewind,
    FastForward,
    PreviousTrack,
    NextTrack,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteGeneralCommand {
    SetVolume(f64),
    Mute(bool),
    ToggleMute,
    SetSubtitleStreamIndex(i32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemotePlayRequest {
    pub item_id: String,
    pub media_source_id: Option<String>,
    pub audio_stream_index: Option<i32>,
    pub subtitle_stream_index: Option<i32>,
    pub start_position_ticks: i64,
    pub playlist_item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyncPlayQueueUpdate {
    pub reason: Option<String>,
    pub last_update: Option<String>,
    pub is_playing: Option<bool>,
    pub current_item: Option<RemotePlayRequest>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyncPlayCommand {
    pub command: String,
    pub position_ticks: Option<i64>,
    pub when: Option<String>,
    pub emitted_at: Option<String>,
    pub playlist_item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteControlCommand {
    Play(RemotePlayRequest),
    Playstate {
        command: RemotePlaystateCommand,
        seek_position_ticks: Option<i64>,
    },
    General(RemoteGeneralCommand),
    SyncPlay(SyncPlayCommand),
    SyncPlayQueue(SyncPlayQueueUpdate),
    SyncPlayGroupChanged,
    SyncPlayGroupError(&'static str),
    SyncPlayGroupLeft,
}

fn as_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

fn as_f64(value: &Value) -> Option<f64> {
    let number = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))?;
    number.is_finite().then_some(number)
}

fn play_item_id(data: &Value) -> Option<String> {
    let start_index = data["StartIndex"].as_u64().unwrap_or(0) as usize;
    let id = if let Some(items) = data["ItemIds"].as_array() {
        items.get(start_index)?.as_str()?
    } else {
        data["ItemIds"].as_str()?.split(',').nth(start_index)?
    };
    (!id.trim().is_empty()).then(|| id.trim().to_string())
}

pub fn parse_message(raw: &str) -> Option<RemoteControlCommand> {
    let message: Value = serde_json::from_str(raw).ok()?;
    let data = &message["Data"];
    match message["MessageType"].as_str()? {
        "SyncPlayGroupUpdate" if data["Type"].as_str() == Some("PlayQueue") => {
            let update = &data["Data"];
            let playlist = update["Playlist"].as_array()?;
            let position = as_i64(&update["PlayingItemIndex"]).unwrap_or(0);
            let current_item = usize::try_from(position)
                .ok()
                .and_then(|position| playlist.get(position))
                .and_then(|item| {
                    let item_id = item["ItemId"].as_str().filter(|id| !id.trim().is_empty())?;
                    Some(RemotePlayRequest {
                        item_id: item_id.to_string(),
                        media_source_id: None,
                        audio_stream_index: None,
                        subtitle_stream_index: None,
                        start_position_ticks: as_i64(&update["StartPositionTicks"])
                            .unwrap_or_default()
                            .max(0),
                        playlist_item_id: item["PlaylistItemId"]
                            .as_str()
                            .filter(|id| !id.trim().is_empty())
                            .map(str::to_string),
                    })
                });
            Some(RemoteControlCommand::SyncPlayQueue(SyncPlayQueueUpdate {
                reason: update["Reason"].as_str().map(str::to_string),
                last_update: update["LastUpdate"].as_str().map(str::to_string),
                is_playing: update["IsPlaying"].as_bool(),
                current_item,
            }))
        }
        "SyncPlayGroupUpdate" => match data["Type"].as_str()? {
            "NotInGroup" => Some(RemoteControlCommand::SyncPlayGroupError(
                "This device is no longer in the SyncPlay group",
            )),
            "GroupDoesNotExist" => Some(RemoteControlCommand::SyncPlayGroupError(
                "The SyncPlay group no longer exists",
            )),
            "LibraryAccessDenied" => Some(RemoteControlCommand::SyncPlayGroupError(
                "This user cannot access all items in the SyncPlay group",
            )),
            "JoinGroupDenied" => Some(RemoteControlCommand::SyncPlayGroupError(
                "Could not join this SyncPlay group",
            )),
            "UserJoined" | "UserLeft" | "GroupJoined" | "StateUpdate" => {
                Some(RemoteControlCommand::SyncPlayGroupChanged)
            }
            "GroupLeft" => Some(RemoteControlCommand::SyncPlayGroupLeft),
            _ => None,
        },
        "SyncPlayCommand" => {
            let command = data["Command"]
                .as_str()
                .or_else(|| data["PlayCommand"].as_str())?;
            matches!(command, "Play" | "Pause" | "Unpause" | "Seek" | "Stop").then(|| {
                RemoteControlCommand::SyncPlay(SyncPlayCommand {
                    command: command.to_string(),
                    position_ticks: as_i64(&data["PositionTicks"]).map(|ticks| ticks.max(0)),
                    when: data["When"].as_str().map(str::to_string),
                    emitted_at: data["EmittedAt"].as_str().map(str::to_string),
                    playlist_item_id: data["PlaylistItemId"]
                        .as_str()
                        .filter(|id| !id.trim().is_empty())
                        .map(str::to_string),
                })
            })
        }
        "Play" => Some(RemoteControlCommand::Play(RemotePlayRequest {
            item_id: play_item_id(data)?,
            media_source_id: data["MediaSourceId"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string),
            audio_stream_index: as_i64(&data["AudioStreamIndex"])
                .and_then(|n| i32::try_from(n).ok())
                .filter(|index| *index >= 0),
            subtitle_stream_index: as_i64(&data["SubtitleStreamIndex"])
                .and_then(|n| i32::try_from(n).ok()),
            start_position_ticks: as_i64(&data["StartPositionTicks"])
                .unwrap_or_default()
                .max(0),
            playlist_item_id: None,
        })),
        "Playstate" => {
            let command = match data["Command"].as_str()? {
                "Pause" => RemotePlaystateCommand::Pause,
                "Unpause" => RemotePlaystateCommand::Unpause,
                "PlayPause" => RemotePlaystateCommand::PlayPause,
                "Stop" => RemotePlaystateCommand::Stop,
                "Seek" => RemotePlaystateCommand::Seek,
                "Rewind" => RemotePlaystateCommand::Rewind,
                "FastForward" => RemotePlaystateCommand::FastForward,
                "PreviousTrack" => RemotePlaystateCommand::PreviousTrack,
                "NextTrack" => RemotePlaystateCommand::NextTrack,
                _ => return None,
            };
            Some(RemoteControlCommand::Playstate {
                command,
                seek_position_ticks: as_i64(&data["SeekPositionTicks"]).map(|n| n.max(0)),
            })
        }
        "GeneralCommand" => {
            let args = &data["Arguments"];
            let command = match data["Name"].as_str()? {
                "SetVolume" => RemoteGeneralCommand::SetVolume(as_f64(&args["Volume"])?),
                "Mute" => RemoteGeneralCommand::Mute(true),
                "Unmute" => RemoteGeneralCommand::Mute(false),
                "ToggleMute" => RemoteGeneralCommand::ToggleMute,
                "SetSubtitleStreamIndex" => RemoteGeneralCommand::SetSubtitleStreamIndex(
                    as_i64(&args["Index"])?.try_into().ok()?,
                ),
                _ => return None,
            };
            Some(RemoteControlCommand::General(command))
        }
        _ => None,
    }
}

pub fn socket_url(server_url: &str, device_id: &str) -> Result<String> {
    let clean = normalize_server_url(server_url);
    let mut url = url::Url::parse(&clean).context("Invalid Jellyfin URL for remote control")?;
    let socket_scheme = match url.scheme() {
        "http" => "ws",
        "https" => "wss",
        scheme => anyhow::bail!("Unsupported Jellyfin WebSocket scheme: {scheme}"),
    };
    url.set_scheme(socket_scheme)
        .map_err(|_| anyhow::anyhow!("Could not form Jellyfin WebSocket URL"))?;
    let path = format!("{}/socket", url.path().trim_end_matches('/'));
    url.set_path(&path);
    url.query_pairs_mut()
        .clear()
        .append_pair("deviceId", device_id);
    Ok(url.into())
}

pub fn start_remote_control(
    session: JellyfinSession,
    jellyfin: std::sync::Arc<JellyfinService>,
    events: futures::channel::mpsc::UnboundedSender<RemoteControlCommand>,
) -> oneshot::Sender<()> {
    let (cancel_tx, cancel_rx) = oneshot::channel();
    crate::tokio_rt::runtime().handle().spawn(async move {
        maintain_connection(session, jellyfin, events, cancel_rx).await;
    });
    cancel_tx
}

async fn maintain_connection(
    session: JellyfinSession,
    jellyfin: std::sync::Arc<JellyfinService>,
    events: futures::channel::mpsc::UnboundedSender<RemoteControlCommand>,
    mut cancel: oneshot::Receiver<()>,
) {
    let mut retry_delay = Duration::from_secs(1);
    loop {
        let result = connect_and_listen(&session, &jellyfin, &events, &mut cancel).await;
        match result {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => log::warn!("Jellyfin remote-control connection failed: {error:#}"),
        }
        tokio::select! {
            _ = &mut cancel => return,
            _ = tokio::time::sleep(retry_delay) => {}
        }
        retry_delay = (retry_delay * 2).min(Duration::from_secs(30));
    }
}

async fn connect_and_listen(
    session: &JellyfinSession,
    jellyfin: &JellyfinService,
    events: &futures::channel::mpsc::UnboundedSender<RemoteControlCommand>,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<bool> {
    let device_id = client_device_id(&session.server_url);
    let address = socket_url(&session.server_url, &device_id)?;
    let mut request = address
        .as_str()
        .into_client_request()
        .context("Could not create Jellyfin WebSocket request")?;
    request.headers_mut().extend(JellyfinService::auth_headers(
        &session.server_url,
        Some(&session.token),
    ));
    let connect = tokio_tungstenite::connect_async(request);
    let (mut socket, _) = tokio::select! {
        _ = &mut *cancel => return Ok(true),
        result = connect => result.context("Could not open Jellyfin remote-control WebSocket")?,
    };
    log::info!("[SyncPlay] Jellyfin WebSocket connected");

    let register =
        jellyfin.register_remote_control_capabilities(&session.server_url, &session.token);
    tokio::select! {
        _ = &mut *cancel => return Ok(true),
        result = register => {
            if let Err(error) = result {
                log::warn!("Could not register Jellyfin remote-control capabilities: {error:#}");
            }
        }
    }

    let mut keep_alive = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(10),
        Duration::from_secs(10),
    );
    keep_alive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = &mut *cancel => {
                let _ = socket.close(None).await;
                return Ok(true);
            }
            _ = keep_alive.tick() => {
                socket.send(Message::Text(r#"{"MessageType":"KeepAlive"}"#.into())).await?;
            }
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        match parse_message(text.as_str()) {
                            Some(command) => {
                                if events.unbounded_send(command).is_err() {
                                    return Ok(false);
                                }
                            }
                            None => {
                                let is_syncplay = serde_json::from_str::<Value>(text.as_str())
                                    .ok()
                                    .and_then(|message| {
                                        message["MessageType"].as_str().map(str::to_string)
                                    })
                                    .is_some_and(|message_type| {
                                        message_type.starts_with("SyncPlay")
                                    });
                                if is_syncplay {
                                    log::warn!(
                                        "[SyncPlay] Ignoring malformed or unsupported WebSocket event"
                                    );
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => socket.send(Message::Pong(payload)).await?,
                    Some(Ok(Message::Close(_))) | None => return Ok(false),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return Err(error.into()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_play_command_and_selects_requested_start_index() {
        let command = parse_message(
            r#"{"MessageType":"Play","Data":{"ItemIds":["movie-a","movie-b"],"StartIndex":1,"MediaSourceId":"source-2","AudioStreamIndex":2,"SubtitleStreamIndex":-1,"StartPositionTicks":420000000}}"#,
        );
        assert_eq!(
            command,
            Some(RemoteControlCommand::Play(RemotePlayRequest {
                item_id: "movie-b".into(),
                media_source_id: Some("source-2".into()),
                audio_stream_index: Some(2),
                subtitle_stream_index: Some(-1),
                start_position_ticks: 420_000_000,
                playlist_item_id: None,
            }))
        );
    }

    #[test]
    fn parses_playstate_and_general_commands_without_assuming_numeric_json_values() {
        assert_eq!(
            parse_message(
                r#"{"MessageType":"Playstate","Data":{"Command":"Seek","SeekPositionTicks":120000000}}"#
            ),
            Some(RemoteControlCommand::Playstate {
                command: RemotePlaystateCommand::Seek,
                seek_position_ticks: Some(120_000_000)
            })
        );
        assert_eq!(
            parse_message(
                r#"{"MessageType":"GeneralCommand","Data":{"Name":"SetVolume","Arguments":{"Volume":"65"}}}"#
            ),
            Some(RemoteControlCommand::General(
                RemoteGeneralCommand::SetVolume(65.0)
            ))
        );
        assert_eq!(
            parse_message(
                r#"{"MessageType":"GeneralCommand","Data":{"Name":"SetSubtitleStreamIndex","Arguments":{"Index":"3"}}}"#
            ),
            Some(RemoteControlCommand::General(
                RemoteGeneralCommand::SetSubtitleStreamIndex(3)
            ))
        );
        assert_eq!(
            parse_message(
                r#"{"MessageType":"Play","Data":{"ItemIds":["track"],"AudioStreamIndex":-1}}"#
            ),
            Some(RemoteControlCommand::Play(RemotePlayRequest {
                item_id: "track".into(),
                media_source_id: None,
                audio_stream_index: None,
                subtitle_stream_index: None,
                start_position_ticks: 0,
                playlist_item_id: None,
            }))
        );
    }

    #[test]
    fn parses_track_navigation_and_ignores_malformed_or_unsupported_commands() {
        assert_eq!(
            parse_message(r#"{"MessageType":"Playstate","Data":{"Command":"NextTrack"}}"#),
            Some(RemoteControlCommand::Playstate {
                command: RemotePlaystateCommand::NextTrack,
                seek_position_ticks: None
            })
        );
        assert_eq!(
            parse_message(r#"{"MessageType":"Playstate","Data":{"Command":"PreviousTrack"}}"#),
            Some(RemoteControlCommand::Playstate {
                command: RemotePlaystateCommand::PreviousTrack,
                seek_position_ticks: None
            })
        );
        assert_eq!(parse_message("not json"), None);
        assert_eq!(
            parse_message(r#"{"MessageType":"Play","Data":{"ItemIds":[]}}"#),
            None
        );
        assert_eq!(
            parse_message(r#"{"MessageType":"Playstate","Data":{"Command":"Unsupported"}}"#),
            None
        );
    }

    #[test]
    fn parses_syncplay_playback_commands() {
        assert_eq!(
            parse_message(
                r#"{"MessageType":"SyncPlayCommand","Data":{"Command":"Seek","PositionTicks":"120000000","When":"2026-01-01T00:00:00Z"}}"#
            ),
            Some(RemoteControlCommand::SyncPlay(SyncPlayCommand {
                command: "Seek".into(),
                position_ticks: Some(120_000_000),
                when: Some("2026-01-01T00:00:00Z".into()),
                emitted_at: None,
                playlist_item_id: None,
            }))
        );
        assert_eq!(
            parse_message(r#"{"MessageType":"SyncPlayCommand","Data":{"Command":"Unsupported"}}"#),
            None
        );
        assert_eq!(
            parse_message(
                r#"{"MessageType":"SyncPlayGroupUpdate","Data":{"Type":"PlayQueue","Data":{"Reason":"NextItem","LastUpdate":"2026-01-01T00:00:02Z","IsPlaying":true,"Playlist":[{"ItemId":"movie-1","PlaylistItemId":"playlist-1"},{"ItemId":"movie-2","PlaylistItemId":"playlist-2"}],"PlayingItemIndex":1,"StartPositionTicks":5000000}}}"#
            ),
            Some(RemoteControlCommand::SyncPlayQueue(SyncPlayQueueUpdate {
                reason: Some("NextItem".into()),
                last_update: Some("2026-01-01T00:00:02Z".into()),
                is_playing: Some(true),
                current_item: Some(RemotePlayRequest {
                    item_id: "movie-2".into(),
                    media_source_id: None,
                    audio_stream_index: None,
                    subtitle_stream_index: None,
                    start_position_ticks: 5_000_000,
                    playlist_item_id: Some("playlist-2".into()),
                }),
            }))
        );
        assert_eq!(
            parse_message(
                r#"{"MessageType":"SyncPlayGroupUpdate","Data":{"Type":"PlayQueue","Data":{"Reason":"RemoveItems","Playlist":[],"PlayingItemIndex":-1}}}"#
            ),
            Some(RemoteControlCommand::SyncPlayQueue(SyncPlayQueueUpdate {
                reason: Some("RemoveItems".into()),
                last_update: None,
                is_playing: None,
                current_item: None,
            }))
        );
        assert_eq!(
            parse_message(
                r#"{"MessageType":"SyncPlayCommand","Data":{"Command":"Pause","When":"2026-01-01T00:00:00Z","EmittedAt":"2025-12-31T23:59:59Z","PlaylistItemId":"playlist-2"}}"#
            ),
            Some(RemoteControlCommand::SyncPlay(SyncPlayCommand {
                command: "Pause".into(),
                position_ticks: None,
                when: Some("2026-01-01T00:00:00Z".into()),
                emitted_at: Some("2025-12-31T23:59:59Z".into()),
                playlist_item_id: Some("playlist-2".into()),
            }))
        );
    }

    #[test]
    fn parses_syncplay_group_membership_and_state_updates() {
        for update_type in ["UserJoined", "UserLeft", "GroupJoined", "StateUpdate"] {
            assert_eq!(
                parse_message(&format!(
                    r#"{{"MessageType":"SyncPlayGroupUpdate","Data":{{"Type":"{update_type}","Data":{{}}}}}}"#
                )),
                Some(RemoteControlCommand::SyncPlayGroupChanged)
            );
        }
        assert_eq!(
            parse_message(
                r#"{"MessageType":"SyncPlayGroupUpdate","Data":{"Type":"JoinGroupDenied","Data":{}}}"#
            ),
            Some(RemoteControlCommand::SyncPlayGroupError(
                "Could not join this SyncPlay group"
            ))
        );
    }

    #[test]
    fn parses_syncplay_membership_errors() {
        assert_eq!(
            parse_message(
                r#"{"MessageType":"SyncPlayGroupUpdate","Data":{"Type":"LibraryAccessDenied","Data":{"Message":"denied"}}}"#
            ),
            Some(RemoteControlCommand::SyncPlayGroupError(
                "This user cannot access all items in the SyncPlay group"
            ))
        );
        assert_eq!(
            parse_message(
                r#"{"MessageType":"SyncPlayGroupUpdate","Data":{"Type":"GroupLeft","Data":{}}}"#
            ),
            Some(RemoteControlCommand::SyncPlayGroupLeft)
        );
    }

    #[test]
    fn builds_websocket_url_preserving_reverse_proxy_path_and_secure_scheme() {
        assert_eq!(
            socket_url("https://media.example/jellyfin/", "device id").unwrap(),
            "wss://media.example/jellyfin/socket?deviceId=device+id"
        );
    }
}
