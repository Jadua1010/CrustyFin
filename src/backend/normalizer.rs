use super::models::{
    CastMember, LiveStreamInfo, LiveTvChannel, LiveTvProgram, MediaItem, MediaSourceItem,
    MediaStreamTrack, SeasonItem,
};
use serde_json::Value;
use std::net::IpAddr;

pub fn normalize_server_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let url = if lower.starts_with("http://") {
        format!("http://{}", &trimmed[7..])
    } else if lower.starts_with("https://") {
        format!("https://{}", &trimmed[8..])
    } else if trimmed.contains("://") {
        // Keep other explicit schemes intact so validators can reject them cleanly
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    };
    url.trim_end_matches('/').to_string()
}

/// Strict validation and canonicalization for Jellyfin server endpoint URLs.
pub fn validate_and_normalize_server_url(raw: &str) -> Result<String, String> {
    let normalized = normalize_server_url(raw);
    if normalized.is_empty() {
        return Err("Server URL cannot be empty".to_string());
    }
    if normalized
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Server URL must not contain whitespace or control characters".to_string());
    }
    let parsed = url::Url::parse(&normalized).map_err(|e| format!("Invalid server URL: {}", e))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(format!(
                "Unsupported URL scheme '{}'; use http:// or https://",
                other
            ));
        }
    }
    let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) else {
        return Err("Server URL must include a hostname or IP address".to_string());
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Server URL must not include embedded credentials".to_string());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("Server URL must not contain query parameters or fragments".to_string());
    }
    let path = parsed.path().trim_end_matches('/');
    let mut out = format!("{}://{}", parsed.scheme(), host);
    if let Some(port) = parsed.port() {
        out.push_str(&format!(":{}", port));
    }
    if !path.is_empty() {
        out.push_str(path);
    }
    Ok(out)
}

/// Validates a server form's two addresses and sorts them into `(home, away)`: either may be
/// left empty, and they may come in either order. A lone address goes where its host says (a
/// private IP or `.local` name is home); of two, the home-network one is tried first.
pub fn validate_dual_endpoints(
    raw_address: &str,
    raw_other: &str,
) -> Result<(Option<String>, Option<String>), String> {
    let clean = |raw: &str| {
        let raw = raw.trim();
        if raw.is_empty() {
            Ok(String::new())
        } else {
            validate_and_normalize_server_url(raw)
        }
    };
    let (mut first, mut second) = (clean(raw_address)?, clean(raw_other)?);
    if first.is_empty() {
        std::mem::swap(&mut first, &mut second);
    }
    if first.is_empty() {
        return Err("Enter the server's address".to_string());
    }
    if !second.is_empty() && !is_probable_local_url(&first) && is_probable_local_url(&second) {
        std::mem::swap(&mut first, &mut second);
    }
    let (local_ep, mut remote_ep) = if !second.is_empty() {
        (Some(first), Some(second))
    } else if is_probable_local_url(&first) {
        (Some(first), None)
    } else {
        (None, Some(first))
    };
    if let (Some(l), Some(r)) = (&local_ep, &remote_ep)
        && server_urls_equal(l, r)
    {
        remote_ep = None;
    }
    Ok((local_ep, remote_ep))
}

/// Validates a direct remote artwork URL before asking Jellyfin to download it (SSRF guard).
pub fn validate_remote_image_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Image URL cannot be empty".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Image URL contains invalid whitespace or control characters".to_string());
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("Invalid image URL: {}", e))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(format!(
                "Image URL must use http:// or https:// (found '{}')",
                other
            ));
        }
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Image URL must not embed credentials".to_string());
    }
    let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) else {
        return Err("Image URL must include a valid host".to_string());
    };
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") || lower == "metadata.google.internal"
    {
        return Err("Refusing loopback or metadata image URL host".to_string());
    }
    if let Ok(ip) = host
        .trim_matches(|c| c == '[' || c == ']')
        .parse::<IpAddr>()
        && is_blocked_ssrf_ip(ip)
    {
        return Err("Refusing loopback, link-local, or unspecified IP image URL".to_string());
    }
    Ok(parsed.to_string())
}

fn is_blocked_ssrf_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_link_local() || v4.is_unspecified(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unspecified() || ((v6.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// Redact anything that looks like a Jellyfin access token in free-form text (log lines, panic
/// messages): values following `api_key=`, `ApiKey=`, `token=`, `Token="` and `X-Emby-Token:`.
pub fn redact_secrets_in_text(text: &str) -> String {
    const MARKERS: &[&str] = &["api_key=", "apikey=", "token=\"", "token=", "x-emby-token:"];
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if let Some(m) = MARKERS.iter().find(|m| lower[i..].starts_with(**m)) {
            out.push_str(&text[i..i + m.len()]);
            i += m.len();
            while i < text.len() && bytes[i] == b' ' {
                out.push(' ');
                i += 1;
            }
            let start = i;
            while i < text.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
                i += 1;
            }
            if i > start {
                out.push_str("[REDACTED]");
            }
            continue;
        }
        let ch = text[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Query parameters that carry a Jellyfin access token (`api_key`, `ApiKey`, `token`).
pub fn is_token_query_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("api_key")
        || key.eq_ignore_ascii_case("apikey")
        || key.eq_ignore_ascii_case("token")
}

/// Strip sensitive `api_key` / `ApiKey` / `token` query parameters from a URL string.
pub fn strip_url_api_key(raw: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(raw) else {
        return raw.to_string();
    };
    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| !is_token_query_key(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        parsed.set_query(None);
    } else {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in kept {
            ser.append_pair(&k, &v);
        }
        let q = ser.finish();
        parsed.set_query(Some(&q));
    }
    parsed.to_string()
}

/// Redact `api_key` / `ApiKey` / `token` query parameters for UI display, clipboard copy, or logs.
pub fn redact_url_token(raw: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(raw) else {
        return raw.to_string();
    };
    let mut changed = false;
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| {
            if is_token_query_key(&k) {
                changed = true;
                (k.into_owned(), "[REDACTED]".to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();
    if changed {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in pairs {
            ser.append_pair(&k, &v);
        }
        let q = ser.finish();
        parsed.set_query(Some(&q));
    }
    parsed.to_string()
}

/// Percent-encode a single Jellyfin URL path identifier safely.
pub fn encode_path_segment(seg: &str) -> String {
    urlencoding::encode(seg).into_owned()
}

pub fn server_urls_equal(a: &str, b: &str) -> bool {
    let na = normalize_server_url(a);
    let nb = normalize_server_url(b);
    !na.is_empty() && na.eq_ignore_ascii_case(&nb)
}

pub fn server_host_label(server_url: &str) -> String {
    let clean = normalize_server_url(server_url);
    let rest = clean
        .strip_prefix("https://")
        .or_else(|| clean.strip_prefix("http://"))
        .unwrap_or(&clean);
    rest.split('/').next().unwrap_or(rest).to_string()
}

pub fn server_origin(server_url: &str) -> String {
    let clean = normalize_server_url(server_url);
    if let Some(scheme_idx) = clean.find("://") {
        let after_scheme = &clean[scheme_idx + 3..];
        let host_end = after_scheme.find('/').unwrap_or(after_scheme.len());
        return clean[..scheme_idx + 3 + host_end].to_string();
    }
    clean
}

static CLIENT_DEVICE_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn fnv1a64_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", hash)
}

/// Register the installation's persistent Jellyfin DeviceId loaded from SQLite.
pub fn set_client_device_id(device_id: &str) {
    let trimmed = device_id.trim();
    if !trimmed.is_empty() {
        let _ = CLIENT_DEVICE_ID.set(trimmed.to_string());
    }
}

pub fn client_device_name() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "macOS Desktop"
    }
    #[cfg(target_os = "windows")]
    {
        "Windows Desktop"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "Desktop"
    }
}

pub fn client_device_prefix() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "crustyfin-mac"
    }
    #[cfg(target_os = "windows")]
    {
        "crustyfin-win"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "crustyfin-desktop"
    }
}

pub fn client_host_label() -> Option<String> {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::env::var("USER"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Return a single stable DeviceId for this CrustyFin installation across all
/// server URLs (LAN and remote HTTPS) so switching endpoints reuses one session
/// instead of registering duplicate Jellyfin devices.
pub fn client_device_id(fallback_server_url: &str) -> String {
    if let Some(id) = CLIENT_DEVICE_ID.get()
        && !id.is_empty()
    {
        return id.clone();
    }
    if let Some(host) = client_host_label() {
        return format!(
            "{}-{}",
            client_device_prefix(),
            fnv1a64_hex(host.to_ascii_lowercase().as_bytes())
        );
    }
    device_id_for_server(fallback_server_url)
}

/// Heuristic check for whether a server URL points to a LAN/local endpoint
/// (loopback, RFC1918 private IP, link-local, Tailscale CGNAT, `.local`/`.lan`/`.home`/`.internal`,
/// or a single-label hostname) vs a remote internet hostname such as a Cloudflare Tunnel.
pub fn is_probable_local_url(url: &str) -> bool {
    let clean = normalize_server_url(url);
    if clean.is_empty() {
        return false;
    }
    let host_raw = server_host_label(&clean);
    let host_port = host_raw.rsplit('@').next().unwrap_or(&host_raw);
    let host = if host_port.starts_with('[') {
        host_port
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    }
    .to_ascii_lowercase();

    if host.is_empty() {
        return false;
    }
    if host == "localhost"
        || host == "::1"
        || host.ends_with(".local")
        || host.ends_with(".lan")
        || host.ends_with(".home")
        || host.ends_with(".internal")
        || host.ends_with(".localdomain")
    {
        return true;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        let o = ip.octets();
        return ip.is_loopback()
            || ip.is_private()
            || ip.is_link_local()
            || (o[0] == 100 && (64..=127).contains(&o[1]));
    }
    if let Ok(ip6) = host.parse::<std::net::Ipv6Addr>() {
        return ip6.is_loopback() || (ip6.segments()[0] & 0xfe00) == 0xfc00;
    }
    !host.contains('.')
}

/// Derive a deterministic per-server-endpoint identifier.
pub fn device_id_for_server(server_url: &str) -> String {
    let origin = server_origin(server_url).to_ascii_lowercase();
    format!(
        "{}-{}",
        client_device_prefix(),
        fnv1a64_hex(origin.as_bytes())
    )
}

/// Build a Jellyfin item image URL.
///
/// Image endpoints are anonymous on Jellyfin, so the access token is deliberately never placed in
/// the URL: URLs end up in logs (GPUI logs failed asset loads verbatim), caches and proxy access
/// logs, and modern servers ignore the legacy `api_key` parameter anyway.
pub fn build_image_url(
    server_url: &str,
    item_id: &str,
    image_type: &str,
    tag: Option<&str>,
    max_width: Option<u32>,
    quality: Option<u32>,
) -> String {
    let clean = normalize_server_url(server_url);
    if clean.is_empty() || item_id.is_empty() {
        return String::new();
    }
    let enc_id = encode_path_segment(item_id);
    let enc_type: String = image_type
        .split('/')
        .map(encode_path_segment)
        .collect::<Vec<_>>()
        .join("/");
    let url = format!("{}/Items/{}/Images/{}", clean, enc_id, enc_type);
    let mut query = vec![format!("quality={}", quality.unwrap_or(90))];
    if let Some(t) = tag.filter(|s| !s.is_empty()) {
        query.push(format!("tag={}", urlencoding::encode(t)));
    }
    if let Some(w) = max_width {
        query.push(format!("maxWidth={}", w));
    }
    format!("{}?{}", url, query.join("&"))
}

pub fn build_user_avatar_url(server_url: &str, user_id: &str, tag: Option<&str>) -> Option<String> {
    let clean = normalize_server_url(server_url);
    if clean.is_empty() || user_id.is_empty() {
        return None;
    }
    let tag_val = tag?;
    if tag_val.is_empty() {
        return None;
    }
    Some(format!(
        "{}/Users/{}/Images/Primary?tag={}&quality=90&maxWidth=300",
        clean,
        encode_path_segment(user_id),
        urlencoding::encode(tag_val)
    ))
}

/// Build a static (DirectPlay) stream URL. The token is never embedded here: mpv authenticates with
/// an `Authorization` header, and only header-less external players get a query token, added at
/// spawn time (see `mpv_runner::spawn_external_player`).
pub fn build_stream_url_with_options(
    server_url: &str,
    item_id: &str,
    media_source_id: Option<&str>,
    is_audio: bool,
) -> String {
    let clean = normalize_server_url(server_url);
    let enc_id = encode_path_segment(item_id);
    let kind = if is_audio { "Audio" } else { "Videos" };
    let mut query = vec!["Static=true".to_string()];
    if let Some(src_id) = media_source_id.filter(|s| !s.is_empty()) {
        query.push(format!("MediaSourceId={}", urlencoding::encode(src_id)));
    }
    format!("{}/{}/{}/stream?{}", clean, kind, enc_id, query.join("&"))
}

/// A channel from `/LiveTv/Channels` (asked for with `addCurrentProgram=true`).
pub fn normalize_live_tv_channel(v: &Value, server_url: &str) -> Option<LiveTvChannel> {
    let id = v["Id"].as_str().filter(|s| !s.is_empty())?.to_string();
    let text = |x: &Value| {
        x.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let logo_url = v["ImageTags"]["Primary"]
        .as_str()
        .map(|tag| build_image_url(server_url, &id, "Primary", Some(tag), Some(300), Some(90)))
        .filter(|u| !u.is_empty());
    let date = |x: &Value| {
        x.as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&chrono::Utc))
    };
    let p = &v["CurrentProgram"];
    let program = text(&p["Name"]).map(|name| LiveTvProgram {
        name,
        episode_title: text(&p["EpisodeTitle"]),
        start: date(&p["StartDate"]),
        end: date(&p["EndDate"]),
    });
    Some(LiveTvChannel {
        name: text(&v["Name"]).unwrap_or_else(|| "Channel".into()),
        number: text(&v["ChannelNumber"]).or_else(|| text(&v["Number"])),
        logo_url,
        program,
        id,
        origin_server_id: None,
        origin_server_name: None,
    })
}

/// Where to play a live stream the server opened, from its `PlaybackInfo` answer: the tuner
/// stream as-is when the server allows that, else the server's own (HLS) transcode.
pub fn live_stream_from_playback_info(
    server_url: &str,
    channel_id: &str,
    info: &Value,
) -> Option<LiveStreamInfo> {
    let src = info["MediaSources"].as_array()?.first()?;
    let media_source_id = src["Id"].as_str().filter(|s| !s.is_empty())?.to_string();
    let text = |x: &Value| x.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let live_stream_id = text(&src["LiveStreamId"]);
    let play_session_id = text(&info["PlaySessionId"]);
    let clean = normalize_server_url(server_url);
    let direct = src["SupportsDirectStream"].as_bool().unwrap_or(true)
        || src["SupportsDirectPlay"].as_bool().unwrap_or(false);
    let url = if direct {
        let mut query = vec![
            "Static=true".to_string(),
            format!("MediaSourceId={}", urlencoding::encode(&media_source_id)),
        ];
        if let Some(ls) = live_stream_id.as_deref() {
            query.push(format!("LiveStreamId={}", urlencoding::encode(ls)));
        }
        if let Some(ps) = play_session_id.as_deref() {
            query.push(format!("PlaySessionId={}", urlencoding::encode(ps)));
        }
        let container = src["Container"]
            .as_str()
            .filter(|c| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric()))
            .map(|c| format!(".{c}"))
            .unwrap_or_default();
        format!(
            "{}/Videos/{}/stream{}?{}",
            clean,
            encode_path_segment(channel_id),
            container,
            query.join("&")
        )
    } else {
        let path = src["TranscodingUrl"]
            .as_str()
            .filter(|p| p.starts_with('/'))?;
        format!("{clean}{path}")
    };
    Some(LiveStreamInfo {
        media_source_id,
        live_stream_id,
        play_session_id,
        url,
    })
}

/// URL of a subtitle stream the server delivers on its own (an external `.srt`/`.ass` file next
/// to the video). Text formats are requested as-is; anything unrecognised as SubRip, which the
/// server converts to. Returns `None` for image formats that need a companion file (VobSub).
pub fn build_subtitle_stream_url(
    server_url: &str,
    item_id: &str,
    media_source_id: Option<&str>,
    stream_index: i32,
    codec: &str,
) -> Option<String> {
    let format = match codec.trim().to_ascii_lowercase().as_str() {
        "ass" => "ass",
        "ssa" => "ssa",
        "webvtt" | "vtt" => "vtt",
        "pgssub" | "pgs" | "sup" | "hdmv_pgs_subtitle" => "sup",
        "dvdsub" | "vobsub" | "dvd_subtitle" | "sub" | "idx" => return None,
        _ => "srt",
    };
    let clean = normalize_server_url(server_url);
    let source = media_source_id.filter(|s| !s.is_empty()).unwrap_or(item_id);
    Some(format!(
        "{}/Videos/{}/{}/Subtitles/{}/Stream.{}",
        clean,
        encode_path_segment(item_id),
        encode_path_segment(source),
        stream_index,
        format
    ))
}

pub fn resolution_rank(res: &str) -> i32 {
    match res {
        "4K HDR" => 6,
        "4K" => 5,
        "1440p HDR" => 4,
        "1440p" => 3,
        "1080p HDR" => 2,
        "1080p" => 1,
        "720p" => 0,
        _ => -1,
    }
}

/// Overviews from some metadata providers (AniDB, TVDB) carry HTML such as `<br>` and `&amp;`,
/// and AniDB adds BBCode like `[i]…[/i]`. The UI renders plain text, so turn line-break tags into
/// newlines, drop other tags and decode the common entities. Display only: the edit-metadata
/// modal reads the raw value separately.
pub fn plain_text_overview(raw: &str) -> String {
    if !raw.contains(['<', '&', '[']) {
        return raw.trim().to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after = &rest[lt + 1..];
        let is_tag = after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        match after
            .find('>')
            .filter(|&gt| is_tag && gt <= 200 && !after[..gt].contains('<'))
        {
            Some(gt) => {
                let name = after[..gt]
                    .trim_start_matches('/')
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if matches!(name.as_str(), "br" | "p" | "div" | "li") {
                    out.push('\n');
                }
                rest = &after[gt + 1..];
            }
            None => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let decoded = [
        "[i]", "[/i]", "[b]", "[/b]", "[u]", "[/u]", "[I]", "[/I]", "[B]", "[/B]", "[U]", "[/U]",
    ]
    .iter()
    .fold(decoded, |s, tag| s.replace(tag, ""));
    // Trim each line and allow at most one blank line between paragraphs.
    let mut cleaned = String::with_capacity(decoded.len());
    let mut blank_run = 0;
    for line in decoded.lines().map(str::trim) {
        if line.is_empty() {
            blank_run += 1;
            if blank_run > 1 || cleaned.is_empty() {
                continue;
            }
        } else {
            blank_run = 0;
        }
        if !cleaned.is_empty() {
            cleaned.push('\n');
        }
        cleaned.push_str(line);
    }
    cleaned.trim_end().to_string()
}

pub fn normalize_jellyfin_item(item: &Value, server_url: &str) -> MediaItem {
    let clean_server = normalize_server_url(server_url);
    let id = item["Id"]
        .as_str()
        .or(item["id"].as_str())
        .unwrap_or_default()
        .to_string();
    let name = item["Name"]
        .as_str()
        .or(item["name"].as_str())
        .unwrap_or("Untitled")
        .to_string();
    let media_type = item["Type"]
        .as_str()
        .or(item["item_type"].as_str())
        .map(|s| s.to_string());
    let series_name = item["SeriesName"]
        .as_str()
        .or(item["series_name"].as_str())
        .map(|s| s.to_string());
    let series_id = item["SeriesId"]
        .as_str()
        .or(item["series_id"].as_str())
        .map(|s| s.to_string());
    let season_id = item["SeasonId"].as_str().map(|s| s.to_string());
    let season_number = item["SeasonNumber"]
        .as_i64()
        .or(item["season_number"].as_i64())
        .or(item["ParentIndexNumber"].as_i64())
        .map(|n| n as i32);
    let episode_number = item["IndexNumber"]
        .as_i64()
        .or(item["episode_number"].as_i64())
        .map(|n| n as i32);
    let album_artist = item["AlbumArtist"]
        .as_str()
        .or(item["album_artist"].as_str())
        .map(|s| s.to_string());
    let year = item["ProductionYear"]
        .as_i64()
        .or(item["year"].as_i64())
        .unwrap_or(0) as i32;
    let overview = plain_text_overview(
        item["Overview"]
            .as_str()
            .or(item["overview"].as_str())
            .unwrap_or_default(),
    );
    let original_title = item["OriginalTitle"]
        .as_str()
        .or(item["original_title"].as_str())
        .map(|s| s.to_string());
    let date_created = item["DateCreated"]
        .as_str()
        .or(item["date_created"].as_str())
        .map(|s| s.to_string());
    let premiere_date = item["PremiereDate"]
        .as_str()
        .or(item["premiere_date"].as_str())
        .map(|s| s.to_string());
    let community_rating = item["CommunityRating"].as_f64().map(|f| f as f32);
    let official_rating = item["OfficialRating"].as_str().map(|s| s.to_string());

    let genres: Vec<String> = item["Genres"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let production_locations: Vec<String> = item["ProductionLocations"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    // Duration & position
    let run_time_ticks = item["RunTimeTicks"].as_i64().unwrap_or(0);
    let total_duration_seconds = if run_time_ticks > 0 {
        Some(run_time_ticks / 10_000_000)
    } else {
        None
    };
    let duration_minutes = total_duration_seconds.map(|s| s / 60).unwrap_or(0);

    let user_data = &item["UserData"];
    let playback_position_ticks = user_data["PlaybackPositionTicks"].as_i64().unwrap_or(0);
    let playback_position_seconds = if playback_position_ticks > 0 {
        Some(playback_position_ticks / 10_000_000)
    } else {
        None
    };
    let is_played = user_data["Played"].as_bool();
    let is_favorite = user_data["IsFavorite"].as_bool();

    // Image tags & URLs
    let image_tags = &item["ImageTags"];
    let primary_tag = image_tags["Primary"]
        .as_str()
        .or(item["PrimaryImageTag"].as_str());
    let backdrop_tags = item["BackdropImageTags"].as_array();
    let has_empty_backdrop_tags = backdrop_tags.is_some_and(|arr| arr.is_empty());
    let first_backdrop_tag = backdrop_tags
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_str());
    let parent_backdrop_tags = item["ParentBackdropImageTags"].as_array();
    let first_parent_backdrop_tag = parent_backdrop_tags
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_str());
    let parent_backdrop_id = item["ParentBackdropItemId"]
        .as_str()
        .or(item["parent_backdrop_item_id"].as_str());

    let logo_tag = image_tags["Logo"].as_str();
    let parent_logo_id = item["ParentLogoItemId"]
        .as_str()
        .or(item["parent_logo_item_id"].as_str());

    let thumb_tag = image_tags["Thumb"].as_str();
    let parent_thumb_id = item["ParentThumbItemId"]
        .as_str()
        .or(item["parent_thumb_item_id"].as_str());
    let parent_thumb_tag = item["ParentThumbImageTag"]
        .as_str()
        .or(item["SeriesThumbImageTag"].as_str());

    let is_episode = media_type
        .as_deref()
        .map(|t| t.eq_ignore_ascii_case("Episode"))
        .unwrap_or(false)
        || (item["IndexNumber"].as_i64().is_some() && series_id.is_some());

    let album_id_ref = item["AlbumId"].as_str();
    let album_primary_tag = item["AlbumPrimaryImageTag"].as_str();

    let poster_url = if let Some(tag) = primary_tag {
        build_image_url(
            &clean_server,
            &id,
            "Primary",
            Some(tag),
            Some(340),
            Some(90),
        )
    } else if let Some(sid) = &series_id {
        build_image_url(&clean_server, sid, "Primary", None, Some(340), Some(90))
    } else if let Some(aid) = album_id_ref {
        build_image_url(
            &clean_server,
            aid,
            "Primary",
            album_primary_tag,
            Some(340),
            Some(90),
        )
    } else {
        build_image_url(&clean_server, &id, "Primary", None, Some(340), Some(90))
    };

    let backdrop_url = if let Some(tag) = first_backdrop_tag {
        build_image_url(
            &clean_server,
            &id,
            "Backdrop/0",
            Some(tag),
            Some(1920),
            Some(85),
        )
    } else if let Some(p_id) = parent_backdrop_id {
        build_image_url(
            &clean_server,
            p_id,
            "Backdrop/0",
            first_parent_backdrop_tag,
            Some(1920),
            Some(85),
        )
    } else if let Some(sid) = &series_id {
        build_image_url(
            &clean_server,
            sid,
            "Backdrop/0",
            first_parent_backdrop_tag,
            Some(1920),
            Some(85),
        )
    } else if let Some(tag) = thumb_tag {
        build_image_url(&clean_server, &id, "Thumb", Some(tag), Some(1920), Some(85))
    } else if !is_episode && !has_empty_backdrop_tags {
        // Movies & TV series with omitted BackdropImageTags may still have Backdrop/0
        build_image_url(&clean_server, &id, "Backdrop/0", None, Some(1920), Some(85))
    } else {
        poster_url.clone()
    };

    let logo_url = if let Some(tag) = logo_tag {
        Some(build_image_url(
            &clean_server,
            &id,
            "Logo",
            Some(tag),
            Some(800),
            Some(90),
        ))
    } else {
        parent_logo_id
            .map(|p_id| build_image_url(&clean_server, p_id, "Logo", None, Some(800), Some(90)))
    };

    let thumb_url = if let Some(tag) = thumb_tag {
        Some(build_image_url(
            &clean_server,
            &id,
            "Thumb",
            Some(tag),
            Some(1920),
            Some(90),
        ))
    } else if is_episode && primary_tag.is_some() {
        // In Jellyfin, an Episode's Primary image IS the 16:9 episode thumbnail frame!
        Some(build_image_url(
            &clean_server,
            &id,
            "Primary",
            primary_tag,
            Some(800),
            Some(90),
        ))
    } else if let Some(p_id) = parent_thumb_id {
        Some(build_image_url(
            &clean_server,
            p_id,
            "Thumb",
            parent_thumb_tag,
            Some(1920),
            Some(90),
        ))
    } else if is_episode {
        Some(poster_url.clone())
    } else {
        None
    };

    // Streams & Sources
    let mut media_streams = Vec::new();
    let mut resolution = String::new();
    let mut audio_codec = "AAC Stereo".to_string();

    let streams_arr_opt = item["MediaStreams"].as_array().or_else(|| {
        item["MediaSources"]
            .as_array()
            .and_then(|sources| sources.first())
            .and_then(|src| src["MediaStreams"].as_array())
    });

    if let Some(streams_arr) = streams_arr_opt {
        for s in streams_arr {
            let index = s["Index"].as_i64().unwrap_or(0) as i32;
            let stream_type = s["Type"].as_str().unwrap_or_default().to_string();
            let codec = s["Codec"].as_str().unwrap_or_default().to_string();
            let language = s["Language"].as_str().map(|l| l.to_string());
            let display_title = s["DisplayTitle"].as_str().map(|d| d.to_string());
            let title = s["Title"].as_str().map(|t| t.to_string());
            let is_default = s["IsDefault"].as_bool();
            let is_forced = s["IsForced"].as_bool();
            let channels = s["Channels"].as_i64().map(|c| c as i32);
            let channel_layout = s["ChannelLayout"].as_str().map(|c| c.to_string());
            let bit_rate = s["BitRate"].as_i64();
            let width = s["Width"].as_i64().map(|w| w as i32);
            let height = s["Height"].as_i64().map(|h| h as i32);

            if stream_type.eq_ignore_ascii_case("Video") {
                let vr = s["VideoRange"].as_str().unwrap_or_default().to_uppercase();
                let vrt = s["VideoRangeType"]
                    .as_str()
                    .unwrap_or_default()
                    .to_uppercase();
                let dt = s["DisplayTitle"]
                    .as_str()
                    .unwrap_or_default()
                    .to_uppercase();
                let ct = s["ColorTransfer"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase();
                let cp = s["ColorPrimaries"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase();
                let has_dovi_title = s["VideoDoViTitle"].as_str().is_some();
                let is_hdr_flag = s["IsHDR"].as_bool().unwrap_or(false);

                let has_dv_token = dt
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|tok| matches!(tok, "DV" | "DOVI" | "DVHE" | "DVAV" | "DOLBYVISION"));
                let is_hdr = vr.contains("HDR")
                    || vr.contains("DOVI")
                    || vrt.contains("HDR")
                    || vrt.contains("DOVI")
                    || dt.contains("HDR")
                    || dt.contains("DOVI")
                    || dt.contains("DOLBY VISION")
                    || has_dv_token
                    || ct.contains("2084")
                    || ct.contains("b67")
                    || cp.contains("bt2020")
                    || has_dovi_title
                    || is_hdr_flag;

                let is_4k = width.map(|w| w >= 3200).unwrap_or(false)
                    || height.map(|h| h >= 1800).unwrap_or(false)
                    || dt.contains("4K")
                    || dt.contains("2160P")
                    || dt.contains("UHD");

                let is_1440p = !is_4k
                    && (width.map(|w| w >= 2400).unwrap_or(false)
                        || height.map(|h| h >= 1350).unwrap_or(false)
                        || dt.contains("1440P")
                        || dt.contains("2K"));

                let is_1080p = !is_4k
                    && !is_1440p
                    && (width.map(|w| w >= 1600).unwrap_or(false)
                        || height.map(|h| h >= 900).unwrap_or(false)
                        || dt.contains("1080P")
                        || dt.contains("FHD"));

                let is_720p = !is_4k
                    && !is_1440p
                    && !is_1080p
                    && (width.map(|w| w >= 1100).unwrap_or(false)
                        || height.map(|h| h >= 650).unwrap_or(false)
                        || dt.contains("720P")
                        || dt.contains("HD"));

                let is_480p = !is_4k
                    && !is_1440p
                    && !is_1080p
                    && !is_720p
                    && (width.map(|w| w > 0).unwrap_or(false)
                        || height.map(|h| h > 0).unwrap_or(false)
                        || dt.contains("480P")
                        || dt.contains("SD"));

                let candidate_res = if is_4k {
                    if is_hdr {
                        "4K HDR".to_string()
                    } else {
                        "4K".to_string()
                    }
                } else if is_1440p {
                    if is_hdr {
                        "1440p HDR".to_string()
                    } else {
                        "1440p".to_string()
                    }
                } else if is_1080p {
                    if is_hdr {
                        "1080p HDR".to_string()
                    } else {
                        "1080p".to_string()
                    }
                } else if is_720p {
                    "720p".to_string()
                } else if is_480p {
                    "480p".to_string()
                } else {
                    String::new()
                };

                if !candidate_res.is_empty()
                    && (resolution.is_empty()
                        || candidate_res.starts_with("4K")
                        || (candidate_res.starts_with("1080p") && !resolution.starts_with("4K")))
                {
                    resolution = candidate_res;
                }
            }

            if stream_type.eq_ignore_ascii_case("Audio") && audio_codec == "AAC Stereo" {
                let layout = channel_layout.clone().unwrap_or_default();
                let codec_upper = codec.to_uppercase();
                audio_codec = if !layout.is_empty() {
                    format!("{} {}", codec_upper, layout)
                } else {
                    codec_upper
                };
            }

            media_streams.push(MediaStreamTrack {
                index,
                stream_type,
                codec,
                language,
                display_title,
                title,
                is_default,
                is_forced,
                channels,
                channel_layout,
                bit_rate,
                width,
                height,
                is_external: s["IsExternal"].as_bool().unwrap_or(false),
            });
        }
    }

    let mut media_sources = Vec::new();
    if let Some(sources_arr) = item["MediaSources"].as_array() {
        for src in sources_arr {
            let src_id = src["Id"].as_str().unwrap_or_default().to_string();
            let src_name = src["Name"].as_str().unwrap_or_default().to_string();
            let src_path = src["Path"].as_str().map(|s| s.to_string());
            let src_container = src["Container"].as_str().map(|s| s.to_string());
            let src_size = src["Size"].as_i64();
            let src_bitrate = src["Bitrate"].as_i64();
            let src_video_type = src["VideoType"].as_str().map(|s| s.to_string());

            let mut src_streams = Vec::new();
            if let Some(streams_arr) = src["MediaStreams"].as_array() {
                for s in streams_arr {
                    src_streams.push(MediaStreamTrack {
                        index: s["Index"].as_i64().unwrap_or(0) as i32,
                        stream_type: s["Type"].as_str().unwrap_or_default().to_string(),
                        codec: s["Codec"].as_str().unwrap_or_default().to_string(),
                        language: s["Language"].as_str().map(|l| l.to_string()),
                        display_title: s["DisplayTitle"].as_str().map(|d| d.to_string()),
                        title: s["Title"].as_str().map(|t| t.to_string()),
                        is_default: s["IsDefault"].as_bool(),
                        is_forced: s["IsForced"].as_bool(),
                        channels: s["Channels"].as_i64().map(|c| c as i32),
                        channel_layout: s["ChannelLayout"].as_str().map(|c| c.to_string()),
                        bit_rate: s["BitRate"].as_i64(),
                        width: s["Width"].as_i64().map(|w| w as i32),
                        height: s["Height"].as_i64().map(|h| h as i32),
                        is_external: s["IsExternal"].as_bool().unwrap_or(false),
                    });
                }
            }

            media_sources.push(MediaSourceItem {
                origin_user_id: None,
                id: src_id,
                name: src_name,
                path: src_path,
                container: src_container,
                size: src_size,
                bitrate: src_bitrate,
                video_type: src_video_type,
                media_streams: src_streams,
                origin_server_id: None,
                origin_server_name: None,
                origin_item_id: None,
                origin_item_title: None,
            });
        }
    }

    if media_streams.is_empty()
        && !media_sources.is_empty()
        && let Some(first_src) = media_sources.first()
        && !first_src.media_streams.is_empty()
    {
        media_streams = first_src.media_streams.clone();
    }

    if resolution.is_empty()
        && (is_episode
            || media_type
                .as_deref()
                .map(|t| t.eq_ignore_ascii_case("Movie"))
                .unwrap_or(false))
    {
        let top_w = item["Width"].as_i64().map(|w| w as i32);
        let top_h = item["Height"].as_i64().map(|h| h as i32);
        if top_w.is_some() || top_h.is_some() {
            let is_4k = top_w.map(|w| w >= 3200).unwrap_or(false)
                || top_h.map(|h| h >= 1800).unwrap_or(false);
            let is_1080p = !is_4k
                && (top_w.map(|w| w >= 1600).unwrap_or(false)
                    || top_h.map(|h| h >= 900).unwrap_or(false));
            let is_720p = !is_4k
                && !is_1080p
                && (top_w.map(|w| w >= 1100).unwrap_or(false)
                    || top_h.map(|h| h >= 650).unwrap_or(false));
            let is_480p = !is_4k
                && !is_1080p
                && !is_720p
                && (top_w.map(|w| w >= 640).unwrap_or(false)
                    || top_h.map(|h| h >= 420).unwrap_or(false));
            if is_4k {
                resolution = "4K".to_string();
            } else if is_1080p {
                resolution = "1080p".to_string();
            } else if is_720p {
                resolution = "720p".to_string();
            } else if is_480p {
                resolution = "480p".to_string();
            } else {
                resolution = "SD".to_string();
            }
        }
    }

    let mut people = Vec::new();
    if let Some(people_arr) = item["People"].as_array() {
        for p in people_arr {
            let pid = p["Id"].as_str().unwrap_or_default().to_string();
            let pname = p["Name"].as_str().unwrap_or_default().to_string();
            let prole = p["Role"].as_str().map(|s| s.to_string());
            let ptype = p["Type"].as_str().map(|s| s.to_string());
            let ptag = p["PrimaryImageTag"].as_str().map(|s| s.to_string());
            // Jellyfin only lists a PrimaryImageTag when the person has a photo. Without one, a
            // by-name /Persons/{name}/Images request is a guaranteed 404 (and an error log line),
            // so the card shows initials instead.
            let pimg = match ptag.as_deref() {
                Some(t) if !pid.is_empty() && !t.is_empty() => Some(format!(
                    "{}/Items/{}/Images/Primary?tag={}&quality=90&maxWidth=400",
                    clean_server,
                    urlencoding::encode(&pid),
                    urlencoding::encode(t)
                )),
                _ => None,
            };

            people.push(CastMember {
                id: pid,
                name: pname,
                role: prole,
                member_type: ptype,
                primary_image_tag: ptag,
                image_url: pimg,
                fallback_image_url: None,
            });
        }
    }

    let rating_str = official_rating.clone().unwrap_or_else(|| {
        if let Some(r) = community_rating {
            format!("{:.1}", r)
        } else {
            "NR".to_string()
        }
    });

    MediaItem {
        origin_user_id: None,
        id,
        title: name,
        series_title: series_name,
        series_id,
        season_id,
        season_number,
        episode_number,
        album_artist,
        year,
        rating: rating_str,
        resolution,
        audio_codec,
        duration_minutes,
        playback_position_seconds,
        total_duration_seconds,
        overview,
        tagline: item["Taglines"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        original_title,
        genres,
        backdrop_url,
        poster_url,
        thumb_url,
        logo_url,
        parent_thumb_item_id: item["ParentThumbItemId"].as_str().map(|s| s.to_string()),
        parent_thumb_image_tag: item["ParentThumbImageTag"].as_str().map(|s| s.to_string()),
        is_played,
        is_favorite,
        direct_play_supported: true,
        media_type,
        stream_url: None,
        media_sources: if media_sources.is_empty() {
            None
        } else {
            Some(media_sources)
        },
        media_streams: if media_streams.is_empty() {
            None
        } else {
            Some(media_streams)
        },
        people: if people.is_empty() {
            None
        } else {
            Some(people)
        },
        community_rating,
        official_rating,
        production_locations: if production_locations.is_empty() {
            None
        } else {
            Some(production_locations)
        },
        date_created,
        premiere_date,
        album: item["Album"].as_str().map(|s| s.to_string()),
        album_id: item["AlbumId"].as_str().map(|s| s.to_string()),
        artists: item["Artists"].as_array().map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        }),
        child_count: item["ChildCount"].as_i64().map(|c| c as i32),
        origin_server_id: None,
        origin_server_name: None,
        provider_ids: parse_provider_ids(item),
        merged_origins: Vec::new(),
        last_played_date: user_data["LastPlayedDate"].as_str().map(|s| s.to_string()),
    }
}

/// An item's `ProviderIds` (`{"Tmdb": "603", "Imdb": "tt0133093"}`), without empty values.
/// Keys keep the server's spelling; `MediaItem::provider_id` matches them case-insensitively.
pub fn parse_provider_ids(item: &Value) -> Option<std::collections::BTreeMap<String, String>> {
    let obj = item.get("ProviderIds")?.as_object()?;
    let ids: std::collections::BTreeMap<String, String> = obj
        .iter()
        .filter_map(|(k, v)| {
            let val = match v {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            (!val.is_empty()).then(|| (k.clone(), val))
        })
        .collect();
    (!ids.is_empty()).then_some(ids)
}

pub fn normalize_season_item(season: &Value, server_url: &str) -> SeasonItem {
    let clean = normalize_server_url(server_url);
    let id = season["Id"].as_str().unwrap_or_default().to_string();
    let name = season["Name"].as_str().unwrap_or("Season").to_string();
    let series_id = season["SeriesId"].as_str().unwrap_or_default().to_string();
    let series_name = season["SeriesName"].as_str().map(|s| s.to_string());
    // Unknown seasons must never be merged with Season 1 or specials (0).
    let season_number = season["IndexNumber"]
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .unwrap_or(-1);
    let overview = season["Overview"].as_str().map(plain_text_overview);
    let is_played = season["UserData"]["Played"].as_bool();
    let primary_image_tag = season["ImageTags"]["Primary"]
        .as_str()
        .map(|s| s.to_string());
    let poster_url = Some(build_image_url(
        &clean,
        &id,
        "Primary",
        primary_image_tag.as_deref(),
        Some(600),
        Some(90),
    ));
    let backdrop_url = Some(build_image_url(
        &clean,
        &series_id,
        "Backdrop/0",
        None,
        Some(1920),
        Some(85),
    ));

    SeasonItem {
        origin_user_id: None,
        id,
        name,
        series_id,
        series_name,
        season_number,
        overview,
        poster_url,
        backdrop_url,
        is_played,
        episode_count: None,
        primary_image_tag,
        origin_server_id: None,
        merged_origins: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_tv_channels_and_streams_are_read_from_the_server_answers() {
        let ch = normalize_live_tv_channel(
            &serde_json::json!({
                "Id": "c1", "Name": " BBC One ", "ChannelNumber": "1",
                "ImageTags": { "Primary": "tag1" },
                "CurrentProgram": {
                    "Name": "News at Ten", "EpisodeTitle": "",
                    "StartDate": "2026-12-12T22:00:00.0000000Z",
                    "EndDate": "2026-12-12T22:30:00.0000000Z"
                }
            }),
            "http://h:8096",
        )
        .unwrap();
        assert_eq!(ch.name, "BBC One");
        assert_eq!(ch.number.as_deref(), Some("1"));
        assert!(
            ch.logo_url
                .as_deref()
                .is_some_and(|u| u.contains("/Items/c1/Images/Primary"))
        );
        let prog = ch.program.unwrap();
        assert_eq!(prog.name, "News at Ten");
        assert_eq!(prog.episode_title, None);
        assert_eq!((prog.end.unwrap() - prog.start.unwrap()).num_minutes(), 30);
        assert!(
            normalize_live_tv_channel(&serde_json::json!({ "Name": "no id" }), "http://h")
                .is_none()
        );

        // Direct: the tuner stream, tied to the opened live stream and play session.
        let direct = live_stream_from_playback_info(
            "http://h:8096/",
            "c1",
            &serde_json::json!({
                "PlaySessionId": "ps1",
                "MediaSources": [{ "Id": "ms1", "LiveStreamId": "ls1", "Container": "ts",
                                   "SupportsDirectStream": true }]
            }),
        )
        .unwrap();
        assert_eq!(
            direct.url,
            "http://h:8096/Videos/c1/stream.ts?Static=true&MediaSourceId=ms1&LiveStreamId=ls1&PlaySessionId=ps1"
        );
        assert_eq!(direct.live_stream_id.as_deref(), Some("ls1"));
        // Not allowed direct: the server's transcode.
        let hls = live_stream_from_playback_info(
            "http://h:8096",
            "c1",
            &serde_json::json!({
                "MediaSources": [{ "Id": "ms1", "SupportsDirectStream": false,
                                   "TranscodingUrl": "/videos/c1/master.m3u8?x=1" }]
            }),
        )
        .unwrap();
        assert_eq!(hls.url, "http://h:8096/videos/c1/master.m3u8?x=1");
        assert!(live_stream_from_playback_info("http://h", "c1", &serde_json::json!({})).is_none());
    }

    #[test]
    fn device_ids_and_url_equality_distinguish_endpoints() {
        assert!(server_urls_equal(
            "HTTPS://jelly.denindavis.com/",
            "https://jelly.denindavis.com"
        ));
        assert!(!server_urls_equal(
            "http://192.168.2.104:8096",
            "https://jelly.denindavis.com"
        ));
        assert_eq!(
            server_host_label("https://jelly.denindavis.com/web/"),
            "jelly.denindavis.com"
        );
        assert_eq!(
            server_host_label("http://192.168.2.104:8096/"),
            "192.168.2.104:8096"
        );

        let lan_id = device_id_for_server("http://192.168.2.104:8096");
        let lan_stream_id =
            device_id_for_server("http://192.168.2.104:8096/Videos/123/stream?Static=true");
        let tunnel_id = device_id_for_server("https://jelly.denindavis.com/");
        assert_eq!(lan_id, lan_stream_id);
        assert_ne!(lan_id, tunnel_id);
    }

    #[test]
    fn local_url_detection_and_unified_client_device_id() {
        assert!(is_probable_local_url("http://192.168.2.104:8096"));
        assert!(is_probable_local_url("https://192.168.1.10:8920"));
        assert!(is_probable_local_url("http://10.0.0.12:8096"));
        assert!(is_probable_local_url("http://172.18.0.5:8096"));
        assert!(is_probable_local_url("http://100.88.1.2:8096"));
        assert!(is_probable_local_url("http://creampi.local:8096"));
        assert!(is_probable_local_url("http://localhost:8096"));
        assert!(is_probable_local_url("http://creampi:8096"));
        assert!(!is_probable_local_url("https://jelly.denindavis.com"));
        assert!(!is_probable_local_url("http://media.example.org:8096"));

        let dev_a = client_device_id("http://192.168.2.104:8096");
        let dev_b = client_device_id("https://jelly.denindavis.com");
        assert_eq!(dev_a, dev_b);
        assert!(dev_a.starts_with(&format!("{}-", client_device_prefix())));
    }

    #[test]
    fn security_validators_and_metadata_edge_cases() {
        assert_eq!(
            validate_and_normalize_server_url("192.168.2.104:8096").as_deref(),
            Ok("http://192.168.2.104:8096")
        );
        assert!(validate_and_normalize_server_url("ftp://192.168.2.104:8096").is_err());
        assert!(validate_and_normalize_server_url("https://user:pass@jelly.example.com").is_err());
        assert!(validate_and_normalize_server_url("https://jelly.example.com:99999").is_err());
        assert!(validate_and_normalize_server_url("https://jelly.example.com?q=1").is_err());
        assert!(!is_probable_local_url(
            "https://user:pass@jelly.example.com"
        ));

        assert!(validate_remote_image_url("https://image.tmdb.org/t/p/original/abc.jpg").is_ok());
        assert!(validate_remote_image_url("http://127.0.0.1:8096/Items/1/Images/Primary").is_err());
        assert!(validate_remote_image_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_remote_image_url("http://[::1]/secret").is_err());
        assert!(validate_remote_image_url("file:///etc/passwd").is_err());

        let redacted = redact_url_token(
            "http://192.168.2.104:8096/Videos/1/stream?Static=true&api_key=SECRET123&MediaSourceId=ms1",
        );
        assert!(!redacted.contains("SECRET123"));
        assert!(redacted.contains("REDACTED"));
        let stripped = strip_url_api_key(
            "http://192.168.2.104:8096/Videos/1/stream?Static=true&api_key=SECRET123",
        );
        assert!(!stripped.contains("SECRET123"));
        assert!(!stripped.contains("api_key"));
        let line = r#"GET http://h/Items/1/Images/Primary?tag=a&api_key=0123abcdEF&x=1 Authorization: MediaBrowser Token="deadbeef99" X-Emby-Token: cafe01 é"#;
        let red = redact_secrets_in_text(line);
        assert!(
            !red.contains("0123abcdEF") && !red.contains("deadbeef99") && !red.contains("cafe01"),
            "{red}"
        );
        assert!(
            red.contains("tag=a&api_key=[REDACTED]&x=1") && red.ends_with(" é"),
            "{red}"
        );
        // Modern `ApiKey` spelling is treated as a secret too.
        assert!(
            !redact_url_token("http://h:8096/Videos/1/stream?ApiKey=SECRET123")
                .contains("SECRET123")
        );
        assert!(
            !strip_url_api_key("http://h:8096/Videos/1/stream?apikey=SECRET123")
                .contains("SECRET123")
        );
        // Image and stream URLs never embed the access token.
        let img = build_image_url(
            "http://h:8096",
            "abc",
            "Primary",
            Some("t1"),
            Some(300),
            Some(90),
        );
        assert_eq!(
            img,
            "http://h:8096/Items/abc/Images/Primary?quality=90&tag=t1&maxWidth=300"
        );
        let stream = build_stream_url_with_options("http://h:8096", "abc", Some("ms1"), false);
        assert_eq!(
            stream,
            "http://h:8096/Videos/abc/stream?Static=true&MediaSourceId=ms1"
        );
        // External subtitle files: text formats keep their format, VobSub can't be streamed alone.
        assert_eq!(
            build_subtitle_stream_url("http://h:8096/", "abc", Some("ms1"), 0, "subrip").as_deref(),
            Some("http://h:8096/Videos/abc/ms1/Subtitles/0/Stream.srt")
        );
        assert_eq!(
            build_subtitle_stream_url("http://h:8096", "abc", None, 3, "ASS").as_deref(),
            Some("http://h:8096/Videos/abc/abc/Subtitles/3/Stream.ass")
        );
        assert_eq!(
            build_subtitle_stream_url("http://h:8096", "abc", None, 2, "dvdsub"),
            None
        );

        // Ensure "DVD" / "DVDRip" doesn't trigger false HDR badge and missing dimensions stay empty
        let dvd_item = serde_json::json!({
            "Id": "m1",
            "Name": "Classic Movie",
            "Type": "Movie",
            "MediaSources": [{
                "Id": "ms1",
                "MediaStreams": [{
                    "Type": "Video",
                    "DisplayTitle": "480p DVDRip MPEG2"
                }]
            }]
        });
        let norm = normalize_jellyfin_item(&dvd_item, "http://192.168.2.104:8096");
        assert_eq!(norm.resolution, "480p");

        let unknown_dims = serde_json::json!({
            "Id": "m1b",
            "Name": "Unprobed Movie",
            "Type": "Movie"
        });
        let norm_unknown = normalize_jellyfin_item(&unknown_dims, "http://192.168.2.104:8096");
        assert_eq!(norm_unknown.resolution, "");

        let dv_item = serde_json::json!({
            "Id": "m2",
            "Name": "DV Movie",
            "Type": "Movie",
            "MediaSources": [{
                "Id": "ms2",
                "MediaStreams": [{
                    "Type": "Video",
                    "Width": 3840,
                    "Height": 2160,
                    "DisplayTitle": "4K HEVC DV"
                }]
            }]
        });
        let norm_dv = normalize_jellyfin_item(&dv_item, "http://192.168.2.104:8096");
        assert_eq!(norm_dv.resolution, "4K HDR");
    }

    #[test]
    fn overview_html_becomes_plain_text() {
        assert_eq!(
            plain_text_overview("as \"cowboys\".<br>Meet Spike.<br/>Source: AnimeNfo<br />Note"),
            "as \"cowboys\".\nMeet Spike.\nSource: AnimeNfo\nNote"
        );
        assert_eq!(
            plain_text_overview("<p>One</p><p>Two &amp; three</p>"),
            "One\n\nTwo & three"
        );
        assert_eq!(
            plain_text_overview("Tom &amp; Jerry <i>classic</i>"),
            "Tom & Jerry classic"
        );
        assert_eq!(
            plain_text_overview("words: \"[i]Not The End.[/i]\""),
            "words: \"Not The End.\""
        );
        assert_eq!(plain_text_overview("Track [1] stays"), "Track [1] stays");
        // Not tags: comparisons and stray brackets survive.
        assert_eq!(
            plain_text_overview("x < y and 3<4 > 2"),
            "x < y and 3<4 > 2"
        );
        assert_eq!(plain_text_overview("  plain text  "), "plain text");
    }

    fn eps(a: &str, b: &str) -> (Option<String>, Option<String>) {
        validate_dual_endpoints(a, b).unwrap()
    }

    #[test]
    fn server_addresses_sort_into_home_and_away_in_either_order() {
        let home = normalize_server_url("http://192.168.1.20:8096");
        let away = normalize_server_url("https://jellyfin.example.com");
        assert_eq!(
            eps("http://192.168.1.20:8096", ""),
            (Some(home.clone()), None)
        );
        assert_eq!(
            eps("https://jellyfin.example.com", ""),
            (None, Some(away.clone()))
        );
        // Only the second box filled in.
        assert_eq!(
            eps("", "http://192.168.1.20:8096"),
            (Some(home.clone()), None)
        );
        // Both, either way round.
        let both = (Some(home.clone()), Some(away.clone()));
        assert_eq!(
            eps("http://192.168.1.20:8096", "https://jellyfin.example.com"),
            both
        );
        assert_eq!(
            eps("https://jellyfin.example.com", "http://192.168.1.20:8096"),
            both
        );
        // The same address twice is one address.
        assert_eq!(
            eps("http://192.168.1.20:8096", "http://192.168.1.20:8096/"),
            (Some(home), None)
        );
        assert!(validate_dual_endpoints("  ", "").is_err());
    }
}
