#![allow(dead_code)]

use anyhow::Result;
#[cfg(target_os = "windows")]
use base64::Engine as _;
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

const SECRET_DPAPI_PREFIX: &str = "dpapi:v1:";
/// Shows taken off Next Up (`HiddenNextUp`), for every account.
const HIDDEN_NEXT_UP_KEY: &str = "next_up_hidden.v1";
/// Where the picture-in-picture window was last left (`PipPlacement`), for every account: it
/// belongs to this computer's screens.
const PIP_PLACEMENT_KEY: &str = "pip_window.v1";

fn is_sensitive_setting_key(key: &str) -> bool {
    matches!(
        key,
        "active_session" | "seerr_session_cookie" | "download_encryption_key"
    )
}

#[cfg(target_os = "windows")]
fn protect_secret(plaintext: &str) -> String {
    if plaintext.is_empty() || plaintext.starts_with(SECRET_DPAPI_PREFIX) {
        return plaintext.to_string();
    }
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    let mut data_bytes = plaintext.as_bytes().to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: data_bytes.len() as u32,
        pbData: data_bytes.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok.is_ok() && !out_blob.pbData.is_null() && out_blob.cbData > 0 {
        let encrypted =
            unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
        let b64 = base64::engine::general_purpose::STANDARD.encode(encrypted);
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        }
        format!("{}{}", SECRET_DPAPI_PREFIX, b64)
    } else {
        log::warn!("DPAPI encryption failed; refusing to persist unprotected secret");
        String::new()
    }
}

#[cfg(not(target_os = "windows"))]
fn protect_secret(plaintext: &str) -> String {
    plaintext.to_string()
}

#[cfg(target_os = "windows")]
fn unprotect_secret(stored: &str) -> String {
    let Some(b64) = stored.strip_prefix(SECRET_DPAPI_PREFIX) else {
        // Legacy plaintext row prior to DPAPI migration
        return stored.to_string();
    };
    let Ok(mut cipher) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        return String::new();
    };
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok.is_ok() && !out_blob.pbData.is_null() {
        let plain_slice =
            unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
        let out = String::from_utf8_lossy(plain_slice).into_owned();
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        }
        out
    } else {
        log::warn!("Failed decrypting DPAPI-protected credential");
        String::new()
    }
}

#[cfg(not(target_os = "windows"))]
fn unprotect_secret(stored: &str) -> String {
    stored
        .strip_prefix(SECRET_DPAPI_PREFIX)
        .map(|_| String::new())
        .unwrap_or_else(|| stored.to_string())
}

use super::models::{
    CachedItem, JellyfinServer, JellyfinSession, MpvEngineSettings, UserHomePreferences,
    UserMediaPreferences,
};
use super::normalizer::{is_probable_local_url, normalize_server_url, server_urls_equal};

pub fn server_endpoint_id(server_url: &str) -> String {
    format!("srv::{}", normalize_server_url(server_url).to_lowercase())
}

fn ensure_column(conn: &Connection, table: &str, column: &str, col_type: &str) {
    let pragma = format!("PRAGMA table_info({})", table);
    let exists = conn
        .prepare(&pragma)
        .and_then(|mut stmt| {
            let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
            Ok(rows
                .filter_map(|r| r.ok())
                .any(|name| name.eq_ignore_ascii_case(column)))
        })
        .unwrap_or(false);
    if !exists {
        let alter = format!("ALTER TABLE {} ADD COLUMN {} {}", table, column, col_type);
        let _ = conn.execute(&alter, []);
    }
}

fn resolve_endpoints_for_write(
    server: &JellyfinServer,
    clean_active_url: &str,
) -> (String, Option<String>, Option<String>) {
    let mut temp = server.clone();
    if temp.url.trim().is_empty() {
        temp.url = clean_active_url.to_string();
    }
    let (mut local, mut remote) = temp.normalized_endpoints();
    let active = if !clean_active_url.is_empty() {
        clean_active_url.to_string()
    } else if let Some(l) = &local {
        l.clone()
    } else if let Some(r) = &remote {
        r.clone()
    } else {
        String::new()
    };
    if !active.is_empty() {
        let matches_local = local
            .as_deref()
            .map(|l| server_urls_equal(l, &active))
            .unwrap_or(false);
        let matches_remote = remote
            .as_deref()
            .map(|r| server_urls_equal(r, &active))
            .unwrap_or(false);
        if !matches_local && !matches_remote {
            if is_probable_local_url(&active) && local.is_none() {
                local = Some(active.clone());
            } else if remote.is_none() {
                remote = Some(active.clone());
            }
        }
    }
    (active, local, remote)
}

pub fn default_cache_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(private_temp_fallback_base);

    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|home| home.join("Library").join("Application Support"))
        .unwrap_or_else(private_temp_fallback_base);

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty())
                .map(|home| home.join(".local").join("share"))
        })
        .unwrap_or_else(private_temp_fallback_base);

    #[cfg(target_os = "windows")]
    {
        base.join("JaduaMedia")
    }
    #[cfg(not(target_os = "windows"))]
    {
        base.join("CrustyFin")
    }
}

fn private_temp_fallback_base() -> PathBuf {
    let user_tag = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| format!("uid-{}", std::process::id()));
    let sanitized: String = user_tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    std::env::temp_dir().join(format!("crustyfin-{}", sanitized))
}

pub fn profile_scoped_key(server_url: &str, user_id_or_name: &str) -> String {
    let clean = normalize_server_url(server_url).to_lowercase();
    format!("{}::{}", clean, user_id_or_name.trim())
}

pub struct CacheManager {
    db: Arc<Mutex<Connection>>,
    pub cache_dir: PathBuf,
}

const STARTUP_SOUND_ENABLED_KEY: &str = "startup_sound_enabled";
const MENU_MUSIC_ENABLED_KEY: &str = "menu_music_enabled";
const MUSIC_MODE_KEY: &str = "music_mode";
const MUSIC_VOLUME_PCT_KEY: &str = "music_volume_pct";

impl CacheManager {
    fn db_lock(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn new<P: AsRef<Path>>(cache_dir: P) -> Result<Self> {
        let dir = cache_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }

        let db_path = dir.join("crustyfin_cache.db");
        let conn = Connection::open(&db_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o600));
        }
        Self::init_connection(conn, dir)
    }

    /// Fallback cache that lives only for this run, used when the on-disk database can't be opened
    /// (locked by another instance, corrupt, or unwritable) so the app can still start.
    pub fn new_in_memory<P: AsRef<Path>>(cache_dir: P) -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_connection(conn, cache_dir.as_ref().to_path_buf())
    }

    fn init_connection(conn: Connection, dir: PathBuf) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA mmap_size = 268435456;
             
             CREATE TABLE IF NOT EXISTS media_cache (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 media_type TEXT NOT NULL,
                 container TEXT NOT NULL,
                 primary_image_tag TEXT,
                 playback_position_ticks INTEGER NOT NULL DEFAULT 0,
                 run_time_ticks INTEGER NOT NULL DEFAULT 0,
                 local_path TEXT,
                 updated_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS server_profiles (
                 id TEXT PRIMARY KEY,
                 server_url TEXT NOT NULL,
                 user_id TEXT NOT NULL,
                 username TEXT NOT NULL,
                 auth_token TEXT NOT NULL,
                 server_name TEXT,
                 server_id TEXT,
                 primary_image_tag TEXT,
                 is_active INTEGER NOT NULL DEFAULT 1
             );

             CREATE TABLE IF NOT EXISTS saved_servers (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 url TEXT NOT NULL,
                 last_connected TEXT,
                 last_user_id TEXT,
                 last_username TEXT,
                 ping_ms INTEGER,
                 version TEXT
             );

             CREATE TABLE IF NOT EXISTS app_settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )?;

        ensure_column(&conn, "server_profiles", "local_url", "TEXT");
        ensure_column(&conn, "server_profiles", "remote_url", "TEXT");
        ensure_column(&conn, "saved_servers", "local_url", "TEXT");
        ensure_column(&conn, "saved_servers", "remote_url", "TEXT");
        ensure_column(&conn, "saved_servers", "jellyfin_server_id", "TEXT");
        // Purge any obsolete GitHub PAT saved before the repository became public.
        let _ = conn.execute(
            "DELETE FROM app_settings WHERE key = 'github_update_token'",
            [],
        );

        Ok(Self {
            db: Arc::new(Mutex::new(conn)),
            cache_dir: dir,
        })
    }

    /// Return a single persistent installation DeviceId stored in SQLite so
    /// switching between Local and Remote HTTPS or restarting CrustyFin reuses
    /// the same Jellyfin device registration.
    pub fn get_or_create_device_id(&self) -> String {
        if let Ok(Some(existing)) = self.get_setting("client_device_id") {
            let trimmed = existing.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        // Preserve existing active/saved session's legacy per-endpoint DeviceId on upgrade
        // so the user's current token keeps matching "This Device" instead of duplicating.
        if let Some(sess) = self.get_active_session().or_else(|| {
            self.get_saved_profiles()
                .ok()
                .and_then(|mut list| list.drain(..).next())
        }) && !sess.server_url.trim().is_empty()
        {
            let migrated = super::normalizer::device_id_for_server(&sess.server_url);
            let _ = self.set_setting("client_device_id", &migrated);
            return migrated;
        }
        let host = super::normalizer::client_host_label().unwrap_or_else(|| "desktop".to_string());
        let nanos = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0);
        let seed = format!("{}:{}:{}", host, std::process::id(), nanos);
        let mut hash: u64 = 0xcbf29ce484222325;
        for b in seed.as_bytes() {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        let generated = format!(
            "{}-{:016x}",
            super::normalizer::client_device_prefix(),
            hash
        );
        let _ = self.set_setting("client_device_id", &generated);
        generated
    }

    pub fn insert_media(&self, item: &CachedItem) -> Result<()> {
        let conn = self.db_lock();
        conn.execute(
            "INSERT INTO media_cache (id, name, media_type, container, primary_image_tag, playback_position_ticks, run_time_ticks, local_path, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 playback_position_ticks = excluded.playback_position_ticks,
                 local_path = excluded.local_path,
                 updated_at = excluded.updated_at;",
            params![
                item.id,
                item.name,
                item.media_type,
                item.container,
                item.primary_image_tag,
                item.playback_position_ticks,
                item.run_time_ticks,
                item.local_path,
                item.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn save_profile(
        &self,
        server_url: &str,
        user_id: &str,
        username: &str,
        auth_token: &str,
        server_name: Option<&str>,
        server_id: Option<&str>,
        primary_image_tag: Option<&str>,
    ) -> Result<()> {
        let clean_url = normalize_server_url(server_url);
        anyhow::ensure!(
            !user_id.trim().is_empty() && !auth_token.trim().is_empty(),
            "Sign in again to save this profile"
        );
        let protected_token = protect_secret(auth_token);
        anyhow::ensure!(
            !protected_token.is_empty(),
            "Could not protect the sign-in token"
        );
        let mut db = self.db_lock();
        let conn = db.transaction()?;
        let servers = Self::load_servers_with_conn(&conn)?;
        let matched_server = servers
            .iter()
            .find(|s| s.matches_url(&clean_url))
            .or_else(|| {
                server_id.and_then(|sid| {
                    let tid = sid.trim();
                    if tid.is_empty() {
                        None
                    } else {
                        servers
                            .iter()
                            .find(|s| s.id == format!("srv::{}", tid.to_lowercase()) || s.id == tid)
                    }
                })
            });
        if let Some(server) = matched_server
            && let Some(expected) = Self::saved_identity(&conn, &server.id)?
            && server_id.is_some_and(|id| !id.eq_ignore_ascii_case(&expected))
        {
            anyhow::bail!("Server identity changed");
        }
        let (local_url, remote_url) = matched_server
            .map(|s| s.normalized_endpoints())
            .unwrap_or_else(|| {
                if is_probable_local_url(&clean_url) {
                    (Some(clean_url.clone()), None)
                } else {
                    (None, Some(clean_url.clone()))
                }
            });
        let canonical_url = matched_server
            .map(|s| s.url.clone())
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| clean_url.clone());
        let scoped_id = profile_scoped_key(&canonical_url, user_id);

        // Deduplicate existing profile rows for the same user on any endpoint of the same server
        let mut to_remove = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, server_url, server_id FROM server_profiles WHERE user_id = ?1",
            )?;
            let rows = stmt.query_map(params![user_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            for r in rows.flatten() {
                let (pid, purl, psid) = r;
                if pid == scoped_id {
                    continue;
                }
                let same_url = server_urls_equal(&purl, &clean_url)
                    || matched_server
                        .map(|s| s.matches_url(&purl))
                        .unwrap_or(false);
                let same_sid = match (server_id, psid.as_deref()) {
                    (Some(a), Some(b)) => !a.trim().is_empty() && a.eq_ignore_ascii_case(b.trim()),
                    _ => false,
                };
                if same_url || same_sid {
                    to_remove.push(pid);
                }
            }
        }
        for pid in to_remove {
            conn.execute("DELETE FROM server_profiles WHERE id = ?1", params![pid])?;
        }

        conn.execute(
            "INSERT INTO server_profiles (id, server_url, user_id, username, auth_token, server_name, server_id, primary_image_tag, is_active, local_url, remote_url)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                 server_url = excluded.server_url,
                 username = excluded.username,
                 auth_token = excluded.auth_token,
                 server_name = excluded.server_name,
                 server_id = excluded.server_id,
                 primary_image_tag = excluded.primary_image_tag,
                 is_active = 1,
                 local_url = COALESCE(excluded.local_url, server_profiles.local_url),
                 remote_url = COALESCE(excluded.remote_url, server_profiles.remote_url);",
            params![
                scoped_id,
                clean_url,
                user_id,
                username,
                protected_token,
                server_name,
                server_id,
                primary_image_tag,
                local_url,
                remote_url
            ],
        )?;
        conn.commit()?;
        Ok(())
    }

    pub fn get_saved_profiles(&self) -> Result<Vec<JellyfinSession>> {
        let conn = self.db_lock();
        let mut stmt = conn.prepare("SELECT server_url, user_id, username, auth_token, server_name, server_id, primary_image_tag, local_url, remote_url FROM server_profiles WHERE is_active = 1")?;
        let rows = stmt.query_map([], |row| {
            let stored_tok: String = row.get(3)?;
            Ok(JellyfinSession {
                server_url: row.get(0)?,
                user_id: row.get(1)?,
                username: row.get(2)?,
                token: unprotect_secret(&stored_tok),
                server_name: row.get(4)?,
                server_id: row.get(5)?,
                primary_image_tag: row.get(6)?,
                local_url: row.get(7)?,
                remote_url: row.get(8)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn delete_profile(&self, server_url: Option<&str>, user_id: &str) -> Result<()> {
        let mut db = self.db_lock();
        let conn = db.transaction()?;
        for server in Self::load_servers_with_conn(&conn)? {
            if server_url.is_none_or(|url| server.matches_url(url)) {
                Self::forget_links(&conn, &server.id, Some(user_id))?;
            }
        }
        if let Some(url) = server_url {
            let candidate_urls = self.server_candidate_urls_with_conn(&conn, url);
            let mut stmt = conn.prepare("SELECT id, server_url, local_url, remote_url FROM server_profiles WHERE user_id = ?1")?;
            let rows: Vec<(String, String, Option<String>, Option<String>)> = stmt
                .query_map(params![user_id], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?
                .filter_map(|r| r.ok())
                .collect();
            for (pid, purl, ploc, prem) in rows {
                let matches = candidate_urls.iter().any(|cand| {
                    server_urls_equal(&purl, cand)
                        || ploc
                            .as_deref()
                            .map(|l| server_urls_equal(l, cand))
                            .unwrap_or(false)
                        || prem
                            .as_deref()
                            .map(|r| server_urls_equal(r, cand))
                            .unwrap_or(false)
                });
                if matches {
                    conn.execute("DELETE FROM server_profiles WHERE id = ?1", params![pid])?;
                }
            }
        } else {
            conn.execute(
                "DELETE FROM server_profiles WHERE user_id = ?1",
                params![user_id],
            )?;
        }
        conn.commit()?;
        Ok(())
    }

    pub fn clear_profiles(&self) -> Result<()> {
        let mut db = self.db_lock();
        let conn = db.transaction()?;
        conn.execute(
            "DELETE FROM app_settings WHERE key GLOB 'federation.v2::*'",
            [],
        )?;
        conn.execute("DELETE FROM server_profiles", [])?;
        conn.commit()?;
        Ok(())
    }

    // Servers
    pub fn get_saved_servers(&self) -> Result<Vec<JellyfinServer>> {
        let conn = self.db_lock();
        Self::load_servers_with_conn(&conn)
    }

    pub fn save_server(&self, server: &JellyfinServer) -> Result<()> {
        let (active, local, remote) =
            resolve_endpoints_for_write(server, &normalize_server_url(&server.url));
        let mut normalized = server.clone();
        normalized.url = active.clone();
        normalized.local_url = local;
        normalized.remote_url = remote;
        let conn = self.db_lock();
        Self::save_server_with_conn(&conn, &normalized, &active, None)?;
        Ok(())
    }

    fn save_server_with_conn(
        conn: &Connection,
        server: &JellyfinServer,
        clean_url: &str,
        jellyfin_server_id: Option<&str>,
    ) -> Result<()> {
        let sid_clean = jellyfin_server_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        conn.execute(
            "INSERT INTO saved_servers (id, name, url, local_url, remote_url, last_connected, last_user_id, last_username, ping_ms, version, jellyfin_server_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 url = excluded.url,
                 local_url = excluded.local_url,
                 remote_url = excluded.remote_url,
                 last_connected = excluded.last_connected,
                 last_user_id = excluded.last_user_id,
                 last_username = excluded.last_username,
                 ping_ms = excluded.ping_ms,
                 version = excluded.version,
                 jellyfin_server_id = COALESCE(excluded.jellyfin_server_id, saved_servers.jellyfin_server_id);",
            params![
                server.id,
                server.name,
                clean_url,
                server.local_url,
                server.remote_url,
                server.last_connected,
                server.last_user_id,
                server.last_username,
                server.ping_ms,
                server.version,
                sid_clean,
            ],
        )?;
        Ok(())
    }

    fn load_servers_with_conn(conn: &Connection) -> Result<Vec<JellyfinServer>> {
        let mut stmt = conn.prepare("SELECT id, name, url, local_url, remote_url, last_connected, last_user_id, last_username, ping_ms, version FROM saved_servers ORDER BY last_connected DESC")?;
        let rows = stmt.query_map([], |row| {
            let mut srv = JellyfinServer {
                id: row.get(0)?,
                name: row.get(1)?,
                url: row.get(2)?,
                local_url: row.get(3)?,
                remote_url: row.get(4)?,
                last_connected: row.get(5)?,
                last_user_id: row.get(6)?,
                last_username: row.get(7)?,
                ping_ms: row.get(8)?,
                version: row.get(9)?,
            };
            let (local, remote) = srv.normalized_endpoints();
            srv.local_url = local;
            srv.remote_url = remote;
            Ok(srv)
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    fn find_server_id_for_jellyfin_id(conn: &Connection, jellyfin_id: &str) -> Option<String> {
        let clean_sid = jellyfin_id.trim();
        if clean_sid.is_empty() {
            return None;
        }
        if let Ok(Some(id)) = conn
            .prepare(
                "SELECT id FROM saved_servers WHERE lower(jellyfin_server_id) = lower(?1) LIMIT 1",
            )
            .and_then(|mut s| {
                let mut rows = s.query(params![clean_sid])?;
                Ok(rows.next()?.and_then(|r| r.get::<_, String>(0).ok()))
            })
        {
            return Some(id);
        }
        let mut profile_urls = Vec::new();
        if let Ok(mut stmt) = conn
            .prepare("SELECT server_url FROM server_profiles WHERE lower(server_id) = lower(?1)")
            && let Ok(rows) = stmt.query_map(params![clean_sid], |row| row.get::<_, String>(0))
        {
            for r in rows.flatten() {
                profile_urls.push(r);
            }
        }
        if !profile_urls.is_empty()
            && let Ok(all) = Self::load_servers_with_conn(conn)
        {
            for srv in all {
                if srv.id == clean_sid || profile_urls.iter().any(|u| srv.matches_url(u)) {
                    return Some(srv.id);
                }
            }
        }
        None
    }

    /// Upsert a saved server while preserving dual Local + Remote HTTPS endpoints.
    /// When `jellyfin_server_id` matches an existing logical server row, merges endpoints
    /// into that single server row so LAN & remote URLs stay unified under one server.
    pub fn upsert_server_endpoints(
        &self,
        server: &JellyfinServer,
        jellyfin_server_id: Option<&str>,
        preserve_existing_name: bool,
    ) -> Result<JellyfinServer> {
        let (clean_active, req_local, req_remote) =
            resolve_endpoints_for_write(server, &normalize_server_url(&server.url));
        let conn = self.db_lock();
        let all = Self::load_servers_with_conn(&conn)?;
        let sid_hint = jellyfin_server_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let t = server.id.trim();
                if !t.is_empty() && !t.starts_with("srv::") {
                    Some(t)
                } else {
                    None
                }
            });

        let matched_by_sid =
            sid_hint.and_then(|sid| Self::find_server_id_for_jellyfin_id(&conn, sid));

        let existing = all
            .iter()
            .find(|s| {
                (!clean_active.is_empty() && s.matches_url(&clean_active))
                    || req_local
                        .as_deref()
                        .map(|l| s.matches_url(l))
                        .unwrap_or(false)
                    || req_remote
                        .as_deref()
                        .map(|r| s.matches_url(r))
                        .unwrap_or(false)
                    || matched_by_sid.as_deref() == Some(s.id.as_str())
                    || s.id == server.id
            })
            .cloned();

        // An address already assigned to a different Jellyfin instance must not inherit its profiles.
        if let Some(sid) = sid_hint {
            for old in &all {
                if (old.matches_url(&clean_active)
                    || req_local.as_deref().is_some_and(|u| old.matches_url(u))
                    || req_remote.as_deref().is_some_and(|u| old.matches_url(u))
                    || old.id == server.id)
                    && Self::saved_identity(&conn, &old.id)?
                        .is_some_and(|s| !s.eq_ignore_ascii_case(sid))
                {
                    anyhow::bail!("This address belongs to a different saved Jellyfin server.");
                }
            }
        }
        if let (Some(existing), Some(known_id)) = (&existing, matched_by_sid.as_ref()) {
            anyhow::ensure!(
                &existing.id == known_id,
                "These addresses belong to different saved servers"
            );
        }
        let resolved = if let Some(prev) = existing {
            let name = if preserve_existing_name && !prev.name.trim().is_empty() {
                prev.name.clone()
            } else if !server.name.trim().is_empty() {
                server.name.clone()
            } else {
                prev.name.clone()
            };
            let (prev_local, prev_remote) = prev.normalized_endpoints();
            let merged_local = req_local.or(prev_local);
            let mut merged_remote = req_remote.or(prev_remote);
            if let (Some(l), Some(r)) = (&merged_local, &merged_remote)
                && server_urls_equal(l, r)
            {
                merged_remote = None;
            }
            let active_url = if !clean_active.is_empty() {
                clean_active
            } else if let Some(ref l) = merged_local {
                l.clone()
            } else if let Some(ref r) = merged_remote {
                r.clone()
            } else {
                prev.url.clone()
            };
            JellyfinServer {
                id: prev.id,
                name,
                url: active_url,
                local_url: merged_local,
                remote_url: merged_remote,
                last_connected: server.last_connected.clone().or(prev.last_connected),
                last_user_id: server.last_user_id.clone().or(prev.last_user_id),
                last_username: server.last_username.clone().or(prev.last_username),
                ping_ms: server.ping_ms.or(prev.ping_ms),
                version: server.version.clone().or(prev.version),
            }
        } else {
            let name = if server.name.trim().is_empty() {
                "Jellyfin Server".to_string()
            } else {
                server.name.clone()
            };
            let primary_for_id = req_local
                .as_deref()
                .or(if clean_active.is_empty() {
                    None
                } else {
                    Some(clean_active.as_str())
                })
                .or(req_remote.as_deref())
                .unwrap_or("");
            JellyfinServer {
                id: server_endpoint_id(primary_for_id),
                name,
                url: clean_active,
                local_url: req_local,
                remote_url: req_remote,
                last_connected: server.last_connected.clone(),
                last_user_id: server.last_user_id.clone(),
                last_username: server.last_username.clone(),
                ping_ms: server.ping_ms,
                version: server.version.clone(),
            }
        };

        let active_copy = resolved.url.clone();
        Self::save_server_with_conn(&conn, &resolved, &active_copy, sid_hint)?;
        Ok(resolved)
    }

    pub fn upsert_server_for_url(
        &self,
        server: &JellyfinServer,
        preserve_existing_name: bool,
    ) -> Result<JellyfinServer> {
        self.upsert_server_endpoints(server, None, preserve_existing_name)
    }

    /// Update an explicitly edited server row while preserving exact submitted Local/Remote URLs,
    /// preventing collisions, and migrating saved profiles linked to old endpoints.
    pub fn update_server_by_id(
        &self,
        existing_id: &str,
        server: &JellyfinServer,
        verified_id: &str,
    ) -> Result<JellyfinServer> {
        let clean_local = server
            .local_url
            .as_deref()
            .map(normalize_server_url)
            .filter(|u| !u.is_empty());
        let mut clean_remote = server
            .remote_url
            .as_deref()
            .map(normalize_server_url)
            .filter(|u| !u.is_empty());
        if let (Some(l), Some(r)) = (&clean_local, &clean_remote)
            && server_urls_equal(l, r)
        {
            clean_remote = None;
        }
        let fallback_url = normalize_server_url(&server.url);
        let (final_local, final_remote, clean_url) =
            if clean_local.is_some() || clean_remote.is_some() {
                let active = if !fallback_url.is_empty()
                    && (clean_local
                        .as_deref()
                        .map(|l| server_urls_equal(l, &fallback_url))
                        .unwrap_or(false)
                        || clean_remote
                            .as_deref()
                            .map(|r| server_urls_equal(r, &fallback_url))
                            .unwrap_or(false))
                {
                    fallback_url
                } else {
                    clean_local
                        .clone()
                        .or_else(|| clean_remote.clone())
                        .unwrap_or_default()
                };
                (clean_local, clean_remote, active)
            } else {
                let is_loc = is_probable_local_url(&fallback_url);
                (
                    if is_loc && !fallback_url.is_empty() {
                        Some(fallback_url.clone())
                    } else {
                        None
                    },
                    if !is_loc && !fallback_url.is_empty() {
                        Some(fallback_url.clone())
                    } else {
                        None
                    },
                    fallback_url,
                )
            };

        let mut db = self.db_lock();
        let conn = db.transaction()?;
        let all = Self::load_servers_with_conn(&conn)?;
        let prev = all.iter().find(|s| s.id == existing_id).cloned();
        anyhow::ensure!(prev.is_some(), "The saved server no longer exists");
        anyhow::ensure!(
            Self::find_server_id_for_jellyfin_id(&conn, verified_id)
                .is_none_or(|id| id == existing_id),
            "This instance is already saved separately"
        );
        anyhow::ensure!(
            !verified_id.is_empty()
                && Self::saved_identity(&conn, existing_id)?
                    .is_none_or(|id| id.eq_ignore_ascii_case(verified_id)),
            "Server identity changed"
        );

        for other in &all {
            if other.id != existing_id
                && ((!clean_url.is_empty() && other.matches_url(&clean_url))
                    || final_local
                        .as_deref()
                        .map(|l| other.matches_url(l))
                        .unwrap_or(false)
                    || final_remote
                        .as_deref()
                        .map(|r| other.matches_url(r))
                        .unwrap_or(false))
            {
                anyhow::bail!("This address is already assigned to another saved server.");
            }
        }

        let resolved = JellyfinServer {
            id: existing_id.to_string(),
            name: if server.name.trim().is_empty() {
                prev.as_ref()
                    .map(|p| p.name.clone())
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| "Jellyfin Server".to_string())
            } else {
                server.name.clone()
            },
            url: clean_url.clone(),
            local_url: final_local.clone(),
            remote_url: final_remote.clone(),
            last_connected: server
                .last_connected
                .clone()
                .or_else(|| prev.as_ref().and_then(|p| p.last_connected.clone())),
            last_user_id: server
                .last_user_id
                .clone()
                .or_else(|| prev.as_ref().and_then(|p| p.last_user_id.clone())),
            last_username: server
                .last_username
                .clone()
                .or_else(|| prev.as_ref().and_then(|p| p.last_username.clone())),
            ping_ms: server
                .ping_ms
                .or_else(|| prev.as_ref().and_then(|p| p.ping_ms)),
            version: server
                .version
                .clone()
                .or_else(|| prev.as_ref().and_then(|p| p.version.clone())),
        };

        if let Some(prev_srv) = prev {
            let profiles = {
                let mut stmt = conn.prepare(
                    "SELECT id, server_url, user_id, username, auth_token, server_name, server_id, primary_image_tag
                     FROM server_profiles",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                    ))
                })?;
                let mut v = Vec::new();
                for r in rows {
                    v.push(r?);
                }
                v
            };
            for (old_pid, old_purl, uid, uname, tok, _sname, sid, tag) in profiles {
                if prev_srv.matches_url(&old_purl) {
                    let target_url = if clean_url.is_empty() {
                        &old_purl
                    } else {
                        &clean_url
                    };
                    let new_pid = profile_scoped_key(target_url, &uid);
                    if new_pid != old_pid {
                        conn.execute(
                            "DELETE FROM server_profiles WHERE id = ?1",
                            params![old_pid],
                        )?;
                    }
                    conn.execute(
                        "INSERT INTO server_profiles (id, server_url, user_id, username, auth_token, server_name, server_id, primary_image_tag, is_active, local_url, remote_url)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?10)
                         ON CONFLICT(id) DO UPDATE SET
                             server_url = excluded.server_url,
                             username = excluded.username,
                             auth_token = excluded.auth_token,
                             server_name = excluded.server_name,
                             server_id = excluded.server_id,
                             primary_image_tag = excluded.primary_image_tag,
                             is_active = 1,
                             local_url = excluded.local_url,
                             remote_url = excluded.remote_url;",
                        params![
                            new_pid,
                            target_url,
                            uid,
                            uname,
                            tok,
                            Some(resolved.name.as_str()),
                            sid,
                            tag,
                            final_local.as_deref(),
                            final_remote.as_deref()
                        ],
                    )?;
                }
            }
        }

        Self::save_server_with_conn(&conn, &resolved, &clean_url, Some(verified_id))?;
        conn.commit()?;
        Ok(resolved)
    }

    pub fn update_server_ping(&self, server_url: &str, ping_ms: u64, version: &str) -> Result<()> {
        let conn = self.db_lock();
        let all = Self::load_servers_with_conn(&conn)?;
        for srv in all {
            if srv.matches_url(server_url) {
                conn.execute(
                    "UPDATE saved_servers SET ping_ms = ?1, version = ?2 WHERE id = ?3",
                    params![ping_ms, version, srv.id],
                )?;
            }
        }
        Ok(())
    }

    pub fn remove_server(&self, server_id_or_url: &str) -> Result<()> {
        let mut db = self.db_lock();
        let conn = db.transaction()?;
        let all = Self::load_servers_with_conn(&conn)?;
        let mut matching_urls: Vec<String> = Vec::new();

        for srv in &all {
            if srv.id == server_id_or_url || srv.matches_url(server_id_or_url) {
                Self::forget_links(&conn, &srv.id, None)?;
                matching_urls.push(srv.url.clone());
                if let Some(ref l) = srv.local_url {
                    matching_urls.push(l.clone());
                }
                if let Some(ref r) = srv.remote_url {
                    matching_urls.push(r.clone());
                }
                conn.execute("DELETE FROM saved_servers WHERE id = ?1", params![srv.id])?;
            }
        }
        if matching_urls.is_empty() {
            conn.execute(
                "DELETE FROM saved_servers WHERE id = ?1 OR url = ?1",
                params![server_id_or_url],
            )?;
        }

        // Remove orphaned saved profiles scoped to deleted server URL(s)
        let mut stmt = conn.prepare("SELECT id, server_url FROM server_profiles")?;
        let profs: Vec<(String, String)> = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .filter_map(|r| r.ok())
            .collect();
        for (pid, purl) in profs {
            if matching_urls.iter().any(|u| server_urls_equal(&purl, u))
                || server_urls_equal(&purl, server_id_or_url)
            {
                conn.execute("DELETE FROM server_profiles WHERE id = ?1", params![pid])?;
            }
        }
        drop(stmt);
        conn.commit()?;
        Ok(())
    }

    // App Settings
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.db_lock();
        let mut stmt = conn.prepare("SELECT value FROM app_settings WHERE key = ?1")?;
        let mut rows = stmt.query(params![key])?;
        if let Some(row) = rows.next()? {
            let val: String = row.get(0)?;
            if is_sensitive_setting_key(key) {
                Ok(Some(unprotect_secret(&val)))
            } else {
                Ok(Some(val))
            }
        } else {
            Ok(None)
        }
    }

    pub fn set_setting(&self, key: &str, val: &str) -> Result<()> {
        let conn = self.db_lock();
        let stored = if is_sensitive_setting_key(key) {
            protect_secret(val)
        } else {
            val.to_string()
        };
        anyhow::ensure!(
            val.is_empty() || !stored.is_empty(),
            "Could not protect saved setting"
        );
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
            params![key, stored],
        )?;
        Ok(())
    }

    pub fn get_startup_sound_enabled(&self) -> bool {
        match self.get_setting(STARTUP_SOUND_ENABLED_KEY) {
            Ok(Some(value)) if value == "true" => true,
            Ok(Some(value)) if value == "false" => false,
            Ok(Some(_)) => {
                log::warn!("Invalid saved startup sound setting; defaulting to enabled");
                true
            }
            Ok(None) => true,
            Err(error) => {
                log::warn!(
                    "Could not read startup sound setting; defaulting to enabled: {error:#}"
                );
                true
            }
        }
    }

    pub fn set_startup_sound_enabled(&self, enabled: bool) -> Result<()> {
        self.set_setting(
            STARTUP_SOUND_ENABLED_KEY,
            if enabled { "true" } else { "false" },
        )
    }

    pub fn get_menu_music_enabled(&self) -> bool {
        match self.get_setting(MENU_MUSIC_ENABLED_KEY) {
            Ok(Some(value)) if value == "true" => true,
            Ok(Some(value)) if value == "false" => false,
            Ok(Some(_)) => {
                log::warn!("Invalid saved menu music setting; defaulting to enabled");
                true
            }
            Ok(None) => true,
            Err(error) => {
                log::warn!("Could not read menu music setting; defaulting to enabled: {error:#}");
                true
            }
        }
    }

    pub fn set_menu_music_enabled(&self, enabled: bool) -> Result<()> {
        self.set_setting(
            MENU_MUSIC_ENABLED_KEY,
            if enabled { "true" } else { "false" },
        )
    }

    pub fn get_music_mode(&self) -> crate::backend::models::MusicMode {
        use crate::backend::models::MusicMode;

        match self.get_setting(MUSIC_MODE_KEY) {
            Ok(Some(value)) => {
                if let Some(mode) = MusicMode::from_setting_value(&value) {
                    return mode;
                }
                log::warn!("Invalid saved music setting; using legacy preferences");
            }
            Ok(None) => {}
            Err(error) => {
                log::warn!("Could not read music setting; using legacy preferences: {error:#}");
            }
        }

        match (
            self.get_startup_sound_enabled(),
            self.get_menu_music_enabled(),
        ) {
            (true, true) => MusicMode::StartupAndMenu,
            (true, false) => MusicMode::StartupOnly,
            (false, true) => MusicMode::StartupAndMenu,
            (false, false) => MusicMode::Off,
        }
    }

    pub fn set_music_mode(&self, mode: crate::backend::models::MusicMode) -> Result<()> {
        self.set_setting(MUSIC_MODE_KEY, mode.setting_value())
    }

    pub fn get_music_volume_pct(&self) -> u8 {
        match self.get_setting(MUSIC_VOLUME_PCT_KEY) {
            Ok(Some(value)) => match value.parse::<u8>() {
                Ok(volume) => volume.min(100),
                Err(error) => {
                    log::warn!(
                        "Invalid saved music volume; defaulting to {}%: {error}",
                        crate::backend::models::MUSIC_VOLUME_DEFAULT_PCT
                    );
                    crate::backend::models::MUSIC_VOLUME_DEFAULT_PCT
                }
            },
            Ok(None) => crate::backend::models::MUSIC_VOLUME_DEFAULT_PCT,
            Err(error) => {
                log::warn!(
                    "Could not read music volume; defaulting to {}%: {error:#}",
                    crate::backend::models::MUSIC_VOLUME_DEFAULT_PCT
                );
                crate::backend::models::MUSIC_VOLUME_DEFAULT_PCT
            }
        }
    }

    pub fn set_music_volume_pct(&self, volume: u8) -> Result<()> {
        self.set_setting(MUSIC_VOLUME_PCT_KEY, &volume.min(100).to_string())
    }

    pub fn delete_setting(&self, key: &str) -> Result<()> {
        let conn = self.db_lock();
        conn.execute("DELETE FROM app_settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    fn server_candidate_urls_with_conn(&self, conn: &Connection, server_url: &str) -> Vec<String> {
        let mut urls = Vec::new();
        let clean = normalize_server_url(server_url);
        if !clean.is_empty() {
            urls.push(clean.clone());
        }
        if let Ok(servers) = Self::load_servers_with_conn(conn) {
            for srv in servers {
                if (!clean.is_empty() && srv.matches_url(&clean)) || srv.id == server_url {
                    for u in [Some(srv.url), srv.local_url, srv.remote_url]
                        .into_iter()
                        .flatten()
                    {
                        let cu = normalize_server_url(&u);
                        if !cu.is_empty() && !urls.iter().any(|x| server_urls_equal(x, &cu)) {
                            urls.push(cu);
                        }
                    }
                }
            }
        }
        urls
    }

    pub fn get_active_session(&self) -> Option<JellyfinSession> {
        let raw = self.get_setting("active_session").ok().flatten()?;
        serde_json::from_str::<JellyfinSession>(&raw).ok()
    }

    pub fn set_active_session(&self, session: Option<&JellyfinSession>) -> Result<()> {
        match session {
            Some(s) => {
                let json = serde_json::to_string(s)?;
                self.set_setting("active_session", &json)
            }
            None => self.delete_setting("active_session"),
        }
    }

    pub fn get_media_prefs(&self) -> UserMediaPreferences {
        self.get_setting("media_preferences")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn set_media_prefs(&self, prefs: &UserMediaPreferences) -> Result<()> {
        let json = serde_json::to_string(prefs)?;
        self.set_setting("media_preferences", &json)
    }

    pub fn get_pip_placement(&self) -> Option<crate::backend::models::PipPlacement> {
        self.get_setting(PIP_PLACEMENT_KEY)
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<crate::backend::models::PipPlacement>(&s).ok())
            .filter(|p| p.is_usable())
    }

    pub fn set_pip_placement(
        &self,
        placement: &crate::backend::models::PipPlacement,
    ) -> Result<()> {
        let json = serde_json::to_string(placement)?;
        self.set_setting(PIP_PLACEMENT_KEY, &json)
    }

    fn server_candidate_urls(&self, server_url: &str) -> Vec<String> {
        let mut urls = Vec::new();
        let clean = normalize_server_url(server_url);
        if !clean.is_empty() {
            urls.push(clean.clone());
        }
        if let Ok(servers) = self.get_saved_servers()
            && let Some(srv) = servers.into_iter().find(|s| s.matches_url(server_url))
        {
            let mut extra = vec![srv.url.clone()];
            if let Some(l) = srv.local_url {
                extra.push(l);
            }
            if let Some(r) = srv.remote_url {
                extra.push(r);
            }
            for u in extra {
                let nu = normalize_server_url(&u);
                if !nu.is_empty() && !urls.iter().any(|x| server_urls_equal(x, &nu)) {
                    urls.push(nu);
                }
            }
        }
        urls
    }

    pub fn get_user_media_prefs(&self, server_url: &str, user_id: &str) -> UserMediaPreferences {
        for url in self.server_candidate_urls(server_url) {
            let key = format!("media_preferences::{}", profile_scoped_key(&url, user_id));
            if let Some(prefs) = self
                .get_setting(&key)
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str::<UserMediaPreferences>(&s).ok())
            {
                return prefs;
            }
        }
        self.get_media_prefs()
    }

    pub fn set_user_media_prefs(
        &self,
        server_url: &str,
        user_id: &str,
        prefs: &UserMediaPreferences,
    ) -> Result<()> {
        let json = serde_json::to_string(prefs)?;
        for url in self.server_candidate_urls(server_url) {
            let key = format!("media_preferences::{}", profile_scoped_key(&url, user_id));
            self.set_setting(&key, &json)?;
        }
        let _ = self.set_media_prefs(prefs);
        Ok(())
    }

    pub fn get_user_home_prefs(&self, server_url: &str, user_id: &str) -> UserHomePreferences {
        for url in self.server_candidate_urls(server_url) {
            let key = format!("home_layout::{}", profile_scoped_key(&url, user_id));
            if let Some(prefs) = self
                .get_setting(&key)
                .ok()
                .flatten()
                .and_then(|s| serde_json::from_str::<UserHomePreferences>(&s).ok())
                .map(|p| p.normalized())
            {
                return prefs;
            }
        }
        UserHomePreferences::default()
    }

    pub fn set_user_home_prefs(
        &self,
        server_url: &str,
        user_id: &str,
        prefs: &UserHomePreferences,
    ) -> Result<()> {
        let json = serde_json::to_string(&prefs.normalized())?;
        for url in self.server_candidate_urls(server_url) {
            let key = format!("home_layout::{}", profile_scoped_key(&url, user_id));
            self.set_setting(&key, &json)?;
        }
        Ok(())
    }

    pub fn get_mpv_settings(&self) -> MpvEngineSettings {
        let mut settings: MpvEngineSettings = self
            .get_setting("mpv_settings")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        settings.hwdec = super::models::HwdecCapabilities::detect()
            .resolve_hwdec(&settings.hwdec)
            .to_string();
        settings
    }

    pub fn set_mpv_settings(&self, settings: &MpvEngineSettings) -> Result<()> {
        let json = serde_json::to_string(settings)?;
        self.set_setting("mpv_settings", &json)
    }

    /// Shows taken off Next Up, for every account on this device.
    pub fn get_hidden_next_up(&self) -> Vec<super::models::HiddenNextUp> {
        self.get_setting(HIDDEN_NEXT_UP_KEY)
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn set_hidden_next_up(&self, hidden: &[super::models::HiddenNextUp]) -> Result<()> {
        let keep = hidden
            .len()
            .saturating_sub(super::models::HiddenNextUp::MAX_KEPT);
        self.set_setting(HIDDEN_NEXT_UP_KEY, &serde_json::to_string(&hidden[keep..])?)
    }

    // The old global "federation" value has no owner. Never assign it to whoever signs in next.
    fn federation_key(server_id: &str, user_id: &str) -> String {
        format!("federation.v2::{}", serde_json::json!([server_id, user_id]))
    }

    pub fn get_federation_settings(
        &self,
        server_id: &str,
        user_id: &str,
    ) -> super::models::FederationSettings {
        self.get_setting(&Self::federation_key(server_id, user_id))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn set_federation_settings(
        &self,
        server_id: &str,
        user_id: &str,
        settings: &super::models::FederationSettings,
    ) -> Result<()> {
        self.set_setting(
            &Self::federation_key(server_id, user_id),
            &serde_json::to_string(settings)?,
        )
    }

    // Forget both this profile's library and links to it from other profiles.
    fn forget_links(conn: &Connection, server_id: &str, user_id: Option<&str>) -> Result<()> {
        Self::forget_hidden_next_up(conn, server_id, user_id)?;
        let mut stmt =
            conn.prepare("SELECT key, value FROM app_settings WHERE key GLOB 'federation.v2::*'")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (key, raw) in rows {
            let matches =
                |sid: &str, uid: &str| sid == server_id && user_id.is_none_or(|id| id == uid);
            let owner =
                serde_json::from_str::<(String, String)>(key.trim_start_matches("federation.v2::"));
            if owner.is_ok_and(|(s, u)| matches(&s, &u)) {
                conn.execute("DELETE FROM app_settings WHERE key=?1", [&key])?;
            } else if let Ok(mut settings) =
                serde_json::from_str::<super::models::FederationSettings>(&raw)
            {
                let before = settings.members.len();
                settings
                    .members
                    .retain(|m| !matches(&m.server_id, &m.user_id));
                if before != settings.members.len() {
                    conn.execute(
                        "UPDATE app_settings SET value=?1 WHERE key=?2",
                        params![serde_json::to_string(&settings)?, key],
                    )?;
                }
            }
        }
        Ok(())
    }

    // The shows this profile took off Next Up go with it.
    fn forget_hidden_next_up(
        conn: &Connection,
        server_id: &str,
        user_id: Option<&str>,
    ) -> Result<()> {
        let raw: Option<String> = conn
            .prepare("SELECT value FROM app_settings WHERE key=?1")?
            .query_map([HIDDEN_NEXT_UP_KEY], |row| row.get(0))?
            .next()
            .transpose()?;
        let Some(mut hidden) =
            raw.and_then(|s| serde_json::from_str::<Vec<super::models::HiddenNextUp>>(&s).ok())
        else {
            return Ok(());
        };
        let before = hidden.len();
        hidden.retain(|h| h.server_id != server_id || user_id.is_some_and(|u| u != h.user_id));
        if hidden.len() != before {
            conn.execute(
                "UPDATE app_settings SET value=?1 WHERE key=?2",
                params![serde_json::to_string(&hidden)?, HIDDEN_NEXT_UP_KEY],
            )?;
        }
        Ok(())
    }

    /// Check both aliases before sending a password, including a login from Settings.
    pub fn expected_identity(
        &self,
        local: Option<&str>,
        remote: Option<&str>,
    ) -> Result<Option<String>> {
        let conn = self.db_lock();
        let mut matching = Self::load_servers_with_conn(&conn)?
            .into_iter()
            .filter(|srv| {
                local.is_some_and(|url| srv.matches_url(url))
                    || remote.is_some_and(|url| srv.matches_url(url))
            });
        let Some(saved) = matching.next() else {
            return Ok(None);
        };
        anyhow::ensure!(
            matching.next().is_none(),
            "These addresses belong to different saved servers"
        );
        Self::saved_identity(&conn, &saved.id)
    }

    pub fn jellyfin_id(&self, server: &JellyfinServer) -> Result<Option<String>> {
        Self::saved_identity(&self.db_lock(), &server.id)
    }

    fn saved_identity(conn: &Connection, id: &str) -> Result<Option<String>> {
        let sid: Option<String> = conn.query_row(
            "SELECT jellyfin_server_id FROM saved_servers WHERE id=?1",
            [id],
            |row| row.get(0),
        )?;
        Ok(sid.filter(|s| !s.is_empty()))
    }

    pub fn get_subtitle_settings(&self) -> super::models::SubtitleStyleSettings {
        self.get_setting("subtitle_appearance")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn set_subtitle_settings(
        &self,
        settings: &super::models::SubtitleStyleSettings,
    ) -> Result<()> {
        let json = serde_json::to_string(settings)?;
        self.set_setting("subtitle_appearance", &json)
    }

    pub fn get_theme_preferences(&self) -> super::models::ThemePreferences {
        self.get_setting("theme_preferences")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<super::models::ThemePreferences>(&s).ok())
            .map(|p| p.normalized())
            .unwrap_or_default()
    }

    pub fn set_theme_preferences(&self, prefs: &super::models::ThemePreferences) -> Result<()> {
        let json = serde_json::to_string(&prefs.normalized())?;
        self.set_setting("theme_preferences", &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::models::{HomeSectionConfig, HomeSectionKind, PipPlacement, UiScaleMode};

    #[test]
    fn pip_placement_is_remembered_and_a_broken_one_ignored() {
        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        assert_eq!(cache.get_pip_placement(), None);
        let placed = PipPlacement {
            display: Some("display-uuid".into()),
            x: 2100.0,
            y: 1100.0,
            width: 544.0,
            height: 408.0,
            screen_px: None,
        };
        cache.set_pip_placement(&placed).unwrap();
        assert_eq!(cache.get_pip_placement(), Some(placed));
        cache.set_setting(PIP_PLACEMENT_KEY, "{not json").unwrap();
        assert_eq!(cache.get_pip_placement(), None);
        cache
            .set_setting(PIP_PLACEMENT_KEY, r#"{"x":0,"y":0,"width":0,"height":0}"#)
            .unwrap();
        assert_eq!(cache.get_pip_placement(), None);
    }

    fn saved_server(cache: &CacheManager, key: &str) -> JellyfinServer {
        let url = format!("https://{key}.example.test");
        cache
            .upsert_server_endpoints(
                &JellyfinServer {
                    id: key.into(),
                    name: "Same name".into(),
                    url: url.clone(),
                    local_url: None,
                    remote_url: Some(url),
                    last_connected: None,
                    last_username: None,
                    last_user_id: None,
                    ping_ms: None,
                    version: None,
                },
                Some(key),
                false,
            )
            .unwrap()
    }

    #[test]
    fn links_belong_to_one_primary_account_and_forgetting_is_bidirectional() {
        use crate::backend::models::{FederationMember, FederationSettings};
        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        let a = saved_server(&cache, "a");
        let b = saved_server(&cache, "b");
        let link = |server: &JellyfinServer, user: &str| FederationSettings {
            enabled: true,
            sync_watched: false,
            sync_favorites: false,
            combine_libraries_by_type: false,
            best_copy_only: false,
            members: vec![FederationMember {
                server_id: server.id.clone(),
                server_url: server.url.clone(),
                user_id: user.into(),
            }],
        };
        let settings = link(&b, "kids");
        cache
            .set_setting("federation", &serde_json::to_string(&settings).unwrap())
            .unwrap();
        assert!(!cache.get_federation_settings(&a.id, "guest").enabled);
        cache
            .set_federation_settings(&a.id, "owner", &settings)
            .unwrap();
        assert_eq!(cache.get_federation_settings(&a.id, "owner"), settings);
        assert!(!cache.get_federation_settings(&a.id, "guest").enabled);
        assert!(!cache.get_federation_settings(&b.id, "owner").enabled);
        cache
            .set_federation_settings(&b.id, "kids", &link(&a, "owner"))
            .unwrap();
        cache
            .set_federation_settings(&a.id, "guest", &link(&b, "other"))
            .unwrap();
        for uid in ["kids", "other"] {
            cache
                .save_profile(
                    &b.url,
                    uid,
                    "Same name",
                    "sample-token",
                    None,
                    Some("b"),
                    None,
                )
                .unwrap();
        }
        cache.delete_profile(Some(&b.url), "kids").unwrap();
        assert!(!cache.get_federation_settings(&b.id, "kids").enabled);
        assert!(
            cache
                .get_federation_settings(&a.id, "owner")
                .members
                .is_empty()
        );
        assert_eq!(cache.get_saved_profiles().unwrap()[0].user_id, "other");
        assert_eq!(
            cache.get_federation_settings(&a.id, "guest"),
            link(&b, "other")
        );
    }

    #[test]
    fn shows_taken_off_next_up_go_with_their_profile_or_server() {
        use crate::backend::models::HiddenNextUp;
        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        let a = saved_server(&cache, "a");
        let b = saved_server(&cache, "b");
        for uid in ["kids", "other"] {
            cache
                .save_profile(&b.url, uid, uid, "sample-token", None, Some("b"), None)
                .unwrap();
        }
        let off = |server: &JellyfinServer, user: &str| HiddenNextUp {
            server_id: server.id.clone(),
            user_id: user.into(),
            series_id: "show".into(),
            episode_id: "e1".into(),
        };
        let all = [off(&a, "owner"), off(&b, "kids"), off(&b, "other")];
        cache.set_hidden_next_up(&all).unwrap();
        assert_eq!(cache.get_hidden_next_up(), all);

        cache.delete_profile(Some(&b.url), "kids").unwrap();
        assert_eq!(
            cache.get_hidden_next_up(),
            [off(&a, "owner"), off(&b, "other")]
        );
        cache.remove_server(&a.id).unwrap();
        assert_eq!(cache.get_hidden_next_up(), [off(&b, "other")]);

        let many: Vec<_> = (0..HiddenNextUp::MAX_KEPT + 3)
            .map(|i| HiddenNextUp {
                episode_id: i.to_string(),
                ..off(&b, "other")
            })
            .collect();
        cache.set_hidden_next_up(&many).unwrap();
        let kept = cache.get_hidden_next_up();
        assert_eq!(kept.len(), HiddenNextUp::MAX_KEPT);
        assert_eq!(kept[0].episode_id, "3", "the oldest go first");
        cache.remove_server(&b.id).unwrap();
        assert!(
            cache
                .get_federation_settings(&a.id, "guest")
                .members
                .is_empty()
        );
        assert!(cache.get_saved_profiles().unwrap().is_empty());
    }

    #[test]
    fn server_edits_reject_identity_and_address_collisions_without_changing_accounts() {
        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        let a = saved_server(&cache, "a");
        let b = saved_server(&cache, "b");
        assert!(cache.expected_identity(Some(&a.url), Some(&b.url)).is_err());
        assert_eq!(
            cache
                .expected_identity(None, Some(&a.url))
                .unwrap()
                .as_deref(),
            Some("a")
        );
        assert!(cache.update_server_by_id(&a.id, &b, "a").is_err());
        assert!(cache.update_server_by_id(&a.id, &a, "b").is_err());
        assert!(cache.upsert_server_endpoints(&a, Some("b"), false).is_err());
        assert!(
            cache
                .save_profile(&a.url, "viewer", "viewer", "token", None, Some("b"), None)
                .is_err()
        );
        assert_eq!(cache.get_saved_servers().unwrap().len(), 2);
        assert_eq!(cache.jellyfin_id(&a).unwrap().as_deref(), Some("a"));
        assert_eq!(cache.jellyfin_id(&b).unwrap().as_deref(), Some("b"));
    }

    #[test]
    fn in_memory_fallback_cache_has_full_schema() {
        let c = CacheManager::new_in_memory(std::env::temp_dir()).expect("in-memory cache");
        c.set_setting("k", "v").unwrap();
        assert_eq!(c.get_setting("k").unwrap().as_deref(), Some("v"));
        assert!(c.get_saved_servers().unwrap().is_empty());
        assert!(c.get_saved_profiles().unwrap().is_empty());
        assert!(c.get_active_session().is_none());
    }

    #[test]
    fn startup_sound_setting_defaults_on_and_persists_changes() {
        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        assert!(cache.get_startup_sound_enabled());

        cache.set_startup_sound_enabled(false).unwrap();
        assert!(!cache.get_startup_sound_enabled());

        cache.set_startup_sound_enabled(true).unwrap();
        assert!(cache.get_startup_sound_enabled());
    }

    #[test]
    fn menu_music_setting_defaults_on_and_persists_changes() {
        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        assert!(cache.get_menu_music_enabled());

        cache.set_menu_music_enabled(false).unwrap();
        assert!(!cache.get_menu_music_enabled());

        cache.set_menu_music_enabled(true).unwrap();
        assert!(cache.get_menu_music_enabled());
    }

    #[test]
    fn music_mode_migrates_legacy_preferences_and_persists() {
        use crate::backend::models::MusicMode;

        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        assert_eq!(cache.get_music_mode(), MusicMode::StartupAndMenu);

        cache.set_menu_music_enabled(false).unwrap();
        assert_eq!(cache.get_music_mode(), MusicMode::StartupOnly);

        cache.set_startup_sound_enabled(false).unwrap();
        assert_eq!(cache.get_music_mode(), MusicMode::Off);

        cache.set_music_mode(MusicMode::StartupOnly).unwrap();
        assert_eq!(cache.get_music_mode(), MusicMode::StartupOnly);
    }

    #[test]
    fn music_volume_defaults_to_seventy_five_percent_and_persists() {
        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        assert_eq!(
            cache.get_music_volume_pct(),
            crate::backend::models::MUSIC_VOLUME_DEFAULT_PCT
        );

        cache.set_music_volume_pct(42).unwrap();
        assert_eq!(cache.get_music_volume_pct(), 42);

        cache.set_music_volume_pct(120).unwrap();
        assert_eq!(cache.get_music_volume_pct(), 100);
    }

    #[test]
    fn seerr_session_cookie_is_remembered_as_a_sensitive_setting() {
        let cache = CacheManager::new_in_memory(std::env::temp_dir()).unwrap();
        let cookie = "connect.sid=session-value; Path=/; HttpOnly";
        cache.set_setting("seerr_session_cookie", cookie).unwrap();
        assert_eq!(
            cache
                .get_setting("seerr_session_cookie")
                .unwrap()
                .as_deref(),
            Some(cookie)
        );
        #[cfg(target_os = "windows")]
        {
            let stored: String = cache
                .db_lock()
                .query_row(
                    "SELECT value FROM app_settings WHERE key = 'seerr_session_cookie'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(stored.starts_with(SECRET_DPAPI_PREFIX));
            assert!(!stored.contains("session-value"));
        }
        cache.delete_setting("seerr_session_cookie").unwrap();
        assert_eq!(cache.get_setting("seerr_session_cookie").unwrap(), None);
    }

    #[test]
    fn per_user_home_and_media_prefs_persist_independently() {
        let temp_dir = std::env::temp_dir().join(format!(
            "crustyfin_cache_test_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let cache = CacheManager::new(&temp_dir).expect("create temp CacheManager");

        let mut denin_home = UserHomePreferences {
            ui_scale: UiScaleMode::Large,
            ..Default::default()
        };
        denin_home.sections = vec![
            HomeSectionConfig {
                kind: HomeSectionKind::ContinueWatching,
                enabled: true,
            },
            HomeSectionConfig {
                kind: HomeSectionKind::RecentlyAddedMovies,
                enabled: true,
            },
        ];
        cache
            .set_user_home_prefs("http://192.168.2.104:8096/", "user-denin", &denin_home)
            .unwrap();

        let other_home = cache.get_user_home_prefs("http://192.168.2.104:8096", "user-other");
        assert_eq!(other_home.ui_scale, UiScaleMode::Auto);

        let loaded_denin = cache.get_user_home_prefs("http://192.168.2.104:8096", "user-denin");
        assert_eq!(loaded_denin.ui_scale, UiScaleMode::Large);
        assert_eq!(
            loaded_denin.sections[0].kind,
            HomeSectionKind::ContinueWatching
        );
        assert_eq!(loaded_denin.sections.len(), HomeSectionKind::all().len());

        let denin_media = UserMediaPreferences {
            preferred_audio_language: "mal".into(),
            ..Default::default()
        };
        cache
            .set_user_media_prefs("http://192.168.2.104:8096", "user-denin", &denin_media)
            .unwrap();
        let loaded_media = cache.get_user_media_prefs("http://192.168.2.104:8096/", "user-denin");
        assert_eq!(loaded_media.preferred_audio_language, "mal");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn dual_url_server_merges_endpoints_and_preserves_independent_servers_and_prefs() {
        let temp_dir = std::env::temp_dir().join(format!(
            "crustyfin_multi_srv_test_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let cache = CacheManager::new(&temp_dir).expect("create temp CacheManager");

        let dev1 = cache.get_or_create_device_id();
        let dev2 = cache.get_or_create_device_id();
        assert_eq!(dev1, dev2);
        assert!(dev1.starts_with(&format!(
            "{}-",
            crate::backend::normalizer::client_device_prefix()
        )));

        // Save CreamPi LAN server
        let lan = JellyfinServer {
            id: "2444ca0b1d2d437da09b69a99fc2ca52".into(),
            name: "CreamPi".into(),
            url: "http://192.168.2.104:8096".into(),
            local_url: Some("http://192.168.2.104:8096".into()),
            remote_url: None,
            last_connected: Some("2026-11-26T06:00:00Z".into()),
            last_user_id: Some("user-1".into()),
            last_username: Some("Denin".into()),
            ping_ms: Some(1),
            version: Some("12.4.0".into()),
        };
        let saved_lan = cache
            .upsert_server_endpoints(&lan, Some("2444ca0b1d2d437da09b69a99fc2ca52"), false)
            .unwrap();
        assert_eq!(
            saved_lan.local_url.as_deref(),
            Some("http://192.168.2.104:8096")
        );
        assert_eq!(saved_lan.remote_url, None);

        // Adding Cloudflare Tunnel pointing at the SAME Jellyfin server ID merges into dual-URL row
        let tunnel_req = JellyfinServer {
            id: "2444ca0b1d2d437da09b69a99fc2ca52".into(),
            name: "CreamPi".into(),
            url: "https://jelly.denindavis.com/".into(),
            local_url: None,
            remote_url: Some("https://jelly.denindavis.com/".into()),
            last_connected: Some("2026-11-26T06:10:00Z".into()),
            last_user_id: None,
            last_username: None,
            ping_ms: Some(220),
            version: Some("12.4.0".into()),
        };
        let merged = cache
            .upsert_server_endpoints(&tunnel_req, Some("2444ca0b1d2d437da09b69a99fc2ca52"), true)
            .unwrap();
        assert_eq!(merged.id, saved_lan.id);
        assert_eq!(
            merged.local_url.as_deref(),
            Some("http://192.168.2.104:8096")
        );
        assert_eq!(
            merged.remote_url.as_deref(),
            Some("https://jelly.denindavis.com")
        );
        assert_eq!(
            merged.endpoints_prioritized(),
            vec![
                (true, "http://192.168.2.104:8096".to_string()),
                (false, "https://jelly.denindavis.com".to_string()),
            ]
        );

        // A genuinely different second Jellyfin server stays an independent entry
        let second = JellyfinServer {
            id: "other-server-id".into(),
            name: "FriendsBox".into(),
            url: "http://10.0.0.50:8096".into(),
            local_url: Some("http://10.0.0.50:8096".into()),
            remote_url: None,
            last_connected: Some("2026-11-26T06:20:00Z".into()),
            last_user_id: None,
            last_username: None,
            ping_ms: Some(45),
            version: Some("10.10.0".into()),
        };
        let saved_second = cache
            .upsert_server_endpoints(&second, Some("other-server-id"), false)
            .unwrap();
        let all = cache.get_saved_servers().unwrap();
        assert_eq!(all.len(), 2);

        // User prefs saved while on LAN follow the user seamlessly when switching to Remote HTTPS
        let custom_home = UserHomePreferences {
            ui_scale: UiScaleMode::Large,
            ..Default::default()
        };
        cache
            .set_user_home_prefs("http://192.168.2.104:8096", "user-1", &custom_home)
            .unwrap();
        let loaded_from_remote =
            cache.get_user_home_prefs("https://jelly.denindavis.com", "user-1");
        assert_eq!(loaded_from_remote.ui_scale, UiScaleMode::Large);

        cache.remove_server(&saved_second.id).unwrap();
        let remaining_servers = cache.get_saved_servers().unwrap();
        assert_eq!(remaining_servers.len(), 1);
        assert_eq!(remaining_servers[0].id, saved_lan.id);

        // Profiles encrypt token at rest (DPAPI on Windows) and delete cleanly via either dual-URL
        cache
            .save_profile(
                "http://192.168.2.104:8096",
                "user-1",
                "Denin",
                "tok-secret-xyz",
                Some("Home"),
                Some(&lan.id),
                None,
            )
            .unwrap();
        let loaded_profs = cache.get_saved_profiles().unwrap();
        assert_eq!(loaded_profs.len(), 1);
        assert_eq!(loaded_profs[0].token, "tok-secret-xyz");
        #[cfg(target_os = "windows")]
        {
            let raw_db_tok: String = cache
                .db_lock()
                .query_row(
                    "SELECT auth_token FROM server_profiles WHERE user_id = 'user-1'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(raw_db_tok.starts_with(SECRET_DPAPI_PREFIX));
            assert!(!raw_db_tok.contains("tok-secret-xyz"));
        }
        cache
            .delete_profile(Some("https://jelly.denindavis.com"), "user-1")
            .unwrap();
        assert!(cache.get_saved_profiles().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
