use anyhow::{Context, Result};
use chacha20poly1305::{
    ChaCha20Poly1305, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Semaphore;

use super::{
    cache::CacheManager,
    jellyfin::JellyfinService,
    models::{JellyfinSession, MediaItem},
};

const DOWNLOADS_KEY: &str = "offline_downloads.v1";
const ENCRYPTION_KEY: &str = "download_encryption_key";
// Per-file keys are wrapped by the device key; fixed-size authenticated chunks enable bounded-memory range playback.
const FILE_MAGIC: &[u8; 8] = b"CFDWN001";
const HEADER_LEN: u64 = 8 + 8 + 12 + 48;
const CHUNK_SIZE: usize = 1024 * 1024;
const TAG_SIZE: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Queued,
    Downloading,
    Encrypting,
    CancelRequested,
    Complete,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Downloading | Self::Encrypting | Self::CancelRequested
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Downloading => "Downloading",
            Self::Encrypting => "Encrypting",
            Self::CancelRequested => "Cancelling",
            Self::Complete => "Downloaded",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineDownload {
    pub id: String,
    pub server_url: String,
    pub user_id: String,
    #[serde(default)]
    pub origin_server_id: Option<String>,
    pub item_id: String,
    pub title: String,
    pub media_type: String,
    pub series_title: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    #[serde(default)]
    pub year: i32,
    #[serde(default)]
    pub resolution: String,
    #[serde(default)]
    pub audio_codec: String,
    #[serde(default)]
    pub duration_minutes: i64,
    #[serde(default)]
    pub total_duration_seconds: Option<i64>,
    pub status: DownloadStatus,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub file_fingerprint: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
}

impl OfflineDownload {
    pub fn progress_pct(&self) -> Option<u8> {
        let total = self.total_bytes.filter(|total| *total > 0)?;
        Some(((self.downloaded_bytes.saturating_mul(100) / total).min(100)) as u8)
    }

    pub fn display_title(&self) -> String {
        match (&self.series_title, self.season_number, self.episode_number) {
            (Some(series), Some(season), Some(episode)) => {
                format!("{series} - S{season:02}E{episode:02}: {}", self.title)
            }
            _ => self.title.clone(),
        }
    }

    pub fn media_item(&self) -> MediaItem {
        MediaItem {
            origin_user_id: Some(self.user_id.clone()),
            id: self.item_id.clone(),
            title: self.title.clone(),
            series_title: self.series_title.clone(),
            season_number: self.season_number,
            episode_number: self.episode_number,
            year: self.year,
            resolution: self.resolution.clone(),
            audio_codec: self.audio_codec.clone(),
            duration_minutes: self.duration_minutes,
            total_duration_seconds: self.total_duration_seconds,
            direct_play_supported: true,
            media_type: Some(self.media_type.clone()),
            origin_server_id: self.origin_server_id.clone(),
            ..MediaItem::default()
        }
    }
}

pub struct DownloadPlaybackServer {
    pub url: String,
    shutdown: Arc<AtomicBool>,
}

impl Drop for DownloadPlaybackServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

pub struct DownloadManager {
    cache: Arc<CacheManager>,
    download_dir: PathBuf,
    master_key: [u8; 32],
    records: Mutex<Vec<OfflineDownload>>,
    cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
    download_slots: Semaphore,
}

impl DownloadManager {
    pub fn new(cache: Arc<CacheManager>) -> Result<Self> {
        let download_dir = cache.cache_dir().join("downloads");
        fs::create_dir_all(&download_dir)
            .with_context(|| format!("Create encrypted downloads directory"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&download_dir, fs::Permissions::from_mode(0o700))
                .context("Secure encrypted downloads directory")?;
        }

        let master_key = load_or_create_master_key(&cache)?;
        let saved_records = cache
            .get_setting(DOWNLOADS_KEY)?
            .map(|json| serde_json::from_str::<Vec<OfflineDownload>>(&json))
            .transpose()
            .context("Read saved downloads")?
            .unwrap_or_default();
        let mut changed = false;
        let mut records = Vec::with_capacity(saved_records.len());
        for record in saved_records {
            remove_file_if_exists(&staging_path(&download_dir, &record.id))
                .context("Remove stale plaintext download staging file")?;
            remove_file_if_exists(&partial_path(&download_dir, &record.id))
                .context("Remove stale partial encrypted download")?;
            let failed_or_interrupted = record.status == DownloadStatus::Failed
                || record.status.is_active()
                || (record.status == DownloadStatus::Complete
                    && !complete_path(&download_dir, &record.id).is_file());
            if failed_or_interrupted {
                remove_file_if_exists(&complete_path(&download_dir, &record.id))
                    .context("Remove failed encrypted download")?;
                changed = true;
            } else {
                records.push(record);
            }
        }

        let manager = Self {
            cache,
            download_dir,
            master_key,
            records: Mutex::new(records),
            cancellations: Mutex::new(HashMap::new()),
            download_slots: Semaphore::new(2),
        };
        if changed {
            manager.persist()?;
        }
        Ok(manager)
    }

    fn records_lock(&self) -> MutexGuard<'_, Vec<OfflineDownload>> {
        self.records.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn cancellations_lock(&self) -> MutexGuard<'_, HashMap<String, Arc<AtomicBool>>> {
        self.cancellations.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn snapshot(&self) -> Vec<OfflineDownload> {
        let mut records = self.records_lock().clone();
        records.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        records
    }

    pub fn find(&self, id: &str) -> Option<OfflineDownload> {
        self.records_lock()
            .iter()
            .find(|record| record.id == id)
            .cloned()
    }

    pub fn id_for(server_url: &str, user_id: &str, item_id: &str) -> String {
        let mut digest = Sha256::new();
        digest.update(server_url.trim_end_matches('/').to_ascii_lowercase());
        digest.update([0]);
        digest.update(user_id);
        digest.update([0]);
        digest.update(item_id);
        format!("{:x}", digest.finalize())
    }

    pub fn queue_item(
        &self,
        item: &MediaItem,
        session: &JellyfinSession,
    ) -> Result<(String, bool)> {
        let media_type = item.media_type.as_deref().unwrap_or_default();
        anyhow::ensure!(
            media_type.eq_ignore_ascii_case("Movie") || media_type.eq_ignore_ascii_case("Episode"),
            "Only movies and episodes can be downloaded"
        );

        let id = Self::id_for(&session.server_url, &session.user_id, &item.id);
        let mut records = self.records_lock();
        if let Some(record) = records.iter_mut().find(|record| record.id == id) {
            if matches!(record.status, DownloadStatus::Complete) || record.status.is_active() {
                return Ok((id, false));
            }
            record.status = DownloadStatus::Queued;
            record.downloaded_bytes = 0;
            record.total_bytes = None;
            record.error = None;
            record.created_at = now_seconds();
        } else {
            records.push(OfflineDownload {
                id: id.clone(),
                server_url: session.server_url.clone(),
                user_id: session.user_id.clone(),
                origin_server_id: item.origin_server_id.clone(),
                item_id: item.id.clone(),
                title: item.title.clone(),
                media_type: media_type.to_owned(),
                series_title: item.series_title.clone(),
                season_number: item.season_number,
                episode_number: item.episode_number,
                year: item.year,
                resolution: item.resolution.clone(),
                audio_codec: item.audio_codec.clone(),
                duration_minutes: item.duration_minutes,
                total_duration_seconds: item.total_duration_seconds,
                status: DownloadStatus::Queued,
                downloaded_bytes: 0,
                total_bytes: None,
                file_fingerprint: None,
                error: None,
                created_at: now_seconds(),
            });
        }
        self.cancellations_lock()
            .insert(id.clone(), Arc::new(AtomicBool::new(false)));
        drop(records);
        self.persist()?;
        Ok((id, true))
    }

    pub fn retry(&self, id: &str) -> Result<bool> {
        let mut records = self.records_lock();
        let Some(record) = records.iter_mut().find(|record| record.id == id) else {
            anyhow::bail!("Download no longer exists");
        };
        if record.status.is_active() || record.status == DownloadStatus::Complete {
            return Ok(false);
        }
        record.status = DownloadStatus::Queued;
        record.downloaded_bytes = 0;
        record.total_bytes = None;
        record.error = None;
        record.created_at = now_seconds();
        self.cancellations_lock()
            .insert(id.to_owned(), Arc::new(AtomicBool::new(false)));
        drop(records);
        self.persist()?;
        Ok(true)
    }

    pub fn cancel(&self, id: &str) -> Result<bool> {
        let Some(flag) = self.cancellations_lock().get(id).cloned() else {
            return Ok(false);
        };
        flag.store(true, Ordering::Relaxed);
        let mut records = self.records_lock();
        let Some(record) = records.iter_mut().find(|record| record.id == id) else {
            return Ok(false);
        };
        if !record.status.is_active() {
            return Ok(false);
        }
        record.status = DownloadStatus::CancelRequested;
        drop(records);
        self.persist()?;
        Ok(true)
    }

    pub fn remove(&self, id: &str) -> Result<bool> {
        let Some(record) = self.find(id) else {
            return Ok(false);
        };
        if record.status.is_active() {
            anyhow::bail!("Cancel the download before removing it");
        }
        remove_file_if_exists(&complete_path(&self.download_dir, id))
            .context("Remove encrypted download file")?;
        remove_file_if_exists(&partial_path(&self.download_dir, id))
            .context("Remove partial encrypted download file")?;
        remove_file_if_exists(&staging_path(&self.download_dir, id))
            .context("Remove plaintext download staging file")?;
        let mut records = self.records_lock();
        let Some(index) = records.iter().position(|record| record.id == id) else {
            return Ok(false);
        };
        records.remove(index);
        drop(records);
        self.cancellations_lock().remove(id);
        self.persist()?;
        Ok(true)
    }

    pub fn remove_if_complete(&self, id: &str) -> Result<bool> {
        if self
            .find(id)
            .is_some_and(|record| record.status == DownloadStatus::Complete)
        {
            self.remove(id)
        } else {
            Ok(false)
        }
    }

    pub async fn reconcile_download(
        &self,
        jellyfin: &JellyfinService,
        id: &str,
        server_url: &str,
        user_id: &str,
        token: &str,
    ) -> Result<bool> {
        let Some(record) = self.find(id) else {
            return Ok(false);
        };
        if record.status != DownloadStatus::Complete {
            return Ok(false);
        }

        let Some(metadata) = jellyfin
            .get_item_details_if_exists(server_url, user_id, &record.item_id, token)
            .await?
        else {
            self.remove(id)?;
            return Ok(false);
        };
        if metadata
            .get("MediaSources")
            .and_then(serde_json::Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            self.remove(id)?;
            return Ok(false);
        }

        let fingerprint = server_file_fingerprint(&metadata);
        let missing_file = !complete_path(&self.download_dir, id).is_file();
        if !missing_file {
            match (&record.file_fingerprint, &fingerprint) {
                (None, Some(fingerprint)) => {
                    self.update_record(id, |record| {
                        record.file_fingerprint = Some(fingerprint.clone());
                    })?;
                    return Ok(false);
                }
                (Some(saved), Some(current)) if saved == current => return Ok(false),
                (_, None) => return Ok(false),
                _ => {}
            }
        }

        let mut item = crate::backend::normalizer::normalize_jellyfin_item(&metadata, server_url);
        item.origin_server_id = record.origin_server_id.clone();
        self.requeue_changed_download(id, &item, fingerprint)
    }

    pub fn start_playback_server(&self, id: &str) -> Result<DownloadPlaybackServer> {
        let record = self.find(id).context("Download no longer exists")?;
        anyhow::ensure!(
            record.status == DownloadStatus::Complete,
            "Download is not complete"
        );
        let path = complete_path(&self.download_dir, id);
        anyhow::ensure!(path.is_file(), "Encrypted download file is missing");

        let listener = TcpListener::bind(("127.0.0.1", 0))
            .context("Start local encrypted-download playback")?;
        listener
            .set_nonblocking(true)
            .context("Configure local playback listener")?;
        let address = listener.local_addr()?;
        let mut token_bytes = [0u8; 16];
        getrandom::fill(&mut token_bytes).context("Generate local playback token")?;
        let token = token_bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = shutdown.clone();
        let master_key = self.master_key;
        let download_id = id.to_owned();
        let thread_token = token.clone();
        thread::Builder::new()
            .name("encrypted-download-stream".into())
            .spawn(move || {
                serve_encrypted_download(
                    listener,
                    path,
                    master_key,
                    download_id,
                    thread_token,
                    thread_shutdown,
                );
            })
            .context("Start local encrypted-download stream")?;

        Ok(DownloadPlaybackServer {
            url: format!("http://{address}/{token}"),
            shutdown,
        })
    }

    pub async fn download(
        &self,
        jellyfin: &JellyfinService,
        id: &str,
        server_url: &str,
        user_id: &str,
        token: &str,
    ) -> Result<()> {
        let record = self.find(id).context("Download no longer exists")?;
        anyhow::ensure!(record.status.is_active(), "Download is no longer queued");
        anyhow::ensure!(
            record.user_id == user_id
                && crate::backend::normalizer::server_urls_equal(&record.server_url, server_url),
            "Download belongs to a different server profile"
        );
        let cancellation = self
            .cancellations_lock()
            .get(id)
            .cloned()
            .context("Download cancellation state is missing")?;
        let _slot = self
            .download_slots
            .acquire()
            .await
            .context("Wait for download slot")?;
        if cancellation.load(Ordering::Relaxed) {
            self.update_record(id, |record| {
                record.status = DownloadStatus::Cancelled;
                record.downloaded_bytes = 0;
                record.total_bytes = None;
            })?;
            self.cancellations_lock().remove(id);
            return Ok(());
        }

        match jellyfin
            .get_item_details_if_exists(server_url, user_id, &record.item_id, token)
            .await
        {
            Ok(Some(metadata)) => {
                if let Some(fingerprint) = server_file_fingerprint(&metadata) {
                    self.update_record(id, |record| {
                        record.file_fingerprint = Some(fingerprint);
                    })?;
                }
            }
            Ok(None) => {
                log::warn!(
                    "Jellyfin item {} disappeared before its download began",
                    record.item_id
                );
            }
            Err(error) => {
                log::warn!(
                    "Could not read Jellyfin file metadata for download {}: {error:#}",
                    record.item_id
                );
            }
        }

        let response = jellyfin
            .download_item(server_url, &record.item_id, token)
            .await?;
        let expected_size = response.content_length();
        self.update_record(id, |record| {
            record.status = DownloadStatus::Downloading;
            record.total_bytes = expected_size;
            record.error = None;
        })?;

        let staging = staging_path(&self.download_dir, id);
        let partial = partial_path(&self.download_dir, id);
        let final_path = complete_path(&self.download_dir, id);
        remove_file_if_exists(&staging)
            .context("Clear previous plaintext download staging file")?;
        remove_file_if_exists(&partial).context("Clear partial encrypted download")?;
        // Stage cleartext only during transfer; encrypt it before marking the download complete.
        let staging_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging)
            .context("Create plaintext download staging file")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staging, fs::Permissions::from_mode(0o600))
                .context("Secure plaintext download staging file")?;
        }

        let mut stream = response.bytes_stream();
        let mut file = std::io::BufWriter::with_capacity(CHUNK_SIZE, staging_file);
        let mut downloaded = 0u64;
        while let Some(next) = stream.next().await {
            if cancellation.load(Ordering::Relaxed) {
                break;
            }
            let bytes = next.context("Read downloaded media")?;
            downloaded = downloaded.saturating_add(bytes.len() as u64);
            file.write_all(&bytes)
                .context("Write plaintext download staging file")?;
            self.update_record_memory(id, |record| {
                record.downloaded_bytes = downloaded;
            })?;
        }
        file.flush()
            .context("Flush plaintext download staging file")?;
        drop(file);

        if cancellation.load(Ordering::Relaxed) {
            remove_file_if_exists(&staging).context("Remove cancelled plaintext staging file")?;
            remove_file_if_exists(&partial).context("Remove cancelled encrypted download")?;
            self.update_record(id, |record| {
                record.status = DownloadStatus::Cancelled;
                record.downloaded_bytes = 0;
                record.total_bytes = None;
            })?;
            self.cancellations_lock().remove(id);
            return Ok(());
        }

        anyhow::ensure!(downloaded > 0, "The server returned an empty media file");
        if let Some(expected_size) = expected_size {
            anyhow::ensure!(
                downloaded == expected_size,
                "The media download ended before the full file was received"
            );
        }

        self.update_record(id, |record| {
            record.status = DownloadStatus::Encrypting;
            record.downloaded_bytes = 0;
            record.total_bytes = Some(downloaded);
            record.error = None;
        })?;

        let mut input =
            std::fs::File::open(&staging).context("Open downloaded media for encryption")?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
            .context("Create encrypted download file")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&partial, fs::Permissions::from_mode(0o600))
                .context("Secure encrypted download file")?;
        }

        let (mut header, file_key) = create_file_header(&self.master_key, id)?;
        header[8..16].copy_from_slice(&downloaded.to_be_bytes());
        output
            .write_all(&header)
            .context("Write encrypted download header")?;

        let mut buffer = vec![0u8; CHUNK_SIZE];
        let mut encrypted_bytes = 0u64;
        let mut chunk_index = 0u64;
        while encrypted_bytes < downloaded {
            if cancellation.load(Ordering::Relaxed) {
                break;
            }
            let chunk_len = (downloaded - encrypted_bytes).min(CHUNK_SIZE as u64) as usize;
            input
                .read_exact(&mut buffer[..chunk_len])
                .context("Read downloaded media for encryption")?;
            let encrypted = encrypt_chunk(&file_key, id, chunk_index, &buffer[..chunk_len])?;
            output
                .write_all(&encrypted)
                .context("Write encrypted download chunk")?;
            encrypted_bytes += chunk_len as u64;
            chunk_index += 1;
            self.update_record_memory(id, |record| {
                record.downloaded_bytes = encrypted_bytes;
            })?;
        }

        if cancellation.load(Ordering::Relaxed) {
            drop(input);
            drop(output);
            remove_file_if_exists(&staging).context("Remove cancelled plaintext staging file")?;
            remove_file_if_exists(&partial).context("Remove cancelled encrypted download")?;
            self.update_record(id, |record| {
                record.status = DownloadStatus::Cancelled;
                record.downloaded_bytes = 0;
                record.total_bytes = None;
            })?;
            self.cancellations_lock().remove(id);
            return Ok(());
        }

        output.sync_all().context("Flush encrypted download")?;
        drop(input);
        drop(output);
        remove_file_if_exists(&staging).context("Remove plaintext download staging file")?;

        remove_file_if_exists(&final_path).context("Replace previous encrypted download")?;
        fs::rename(&partial, &final_path).context("Finalize encrypted download file")?;
        self.update_record(id, |record| {
            record.status = DownloadStatus::Complete;
            record.downloaded_bytes = downloaded;
            record.total_bytes = Some(downloaded);
            record.error = None;
        })?;
        self.cancellations_lock().remove(id);
        Ok(())
    }

    fn requeue_changed_download(
        &self,
        id: &str,
        item: &MediaItem,
        fingerprint: Option<String>,
    ) -> Result<bool> {
        let mut records = self.records_lock();
        let Some(record) = records.iter_mut().find(|record| record.id == id) else {
            return Ok(false);
        };
        if record.status != DownloadStatus::Complete {
            return Ok(false);
        }

        remove_file_if_exists(&complete_path(&self.download_dir, id))
            .context("Remove outdated encrypted download")?;
        record.title = item.title.clone();
        record.media_type = item
            .media_type
            .clone()
            .unwrap_or_else(|| record.media_type.clone());
        record.series_title = item.series_title.clone();
        record.season_number = item.season_number;
        record.episode_number = item.episode_number;
        record.year = item.year;
        record.resolution = item.resolution.clone();
        record.audio_codec = item.audio_codec.clone();
        record.duration_minutes = item.duration_minutes;
        record.total_duration_seconds = item.total_duration_seconds;
        record.file_fingerprint = fingerprint;
        record.status = DownloadStatus::Queued;
        record.downloaded_bytes = 0;
        record.total_bytes = None;
        record.error = None;
        record.created_at = now_seconds();
        self.cancellations_lock()
            .insert(id.to_owned(), Arc::new(AtomicBool::new(false)));
        drop(records);
        self.persist()?;
        Ok(true)
    }

    pub fn fail(&self, id: &str, message: String) -> Result<()> {
        let encrypted_cleanup = remove_file_if_exists(&partial_path(&self.download_dir, id));
        let staging_cleanup = remove_file_if_exists(&staging_path(&self.download_dir, id));
        let cleanup_errors = [
            encrypted_cleanup.as_ref().err(),
            staging_cleanup.as_ref().err(),
        ]
        .into_iter()
        .flatten()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ");
        self.update_record(id, |record| {
            record.status = DownloadStatus::Failed;
            record.downloaded_bytes = 0;
            record.error = Some(if cleanup_errors.is_empty() {
                message
            } else {
                format!("{message} (cleanup failed: {cleanup_errors})")
            });
        })?;
        self.cancellations_lock().remove(id);
        encrypted_cleanup.context("Remove failed encrypted download")?;
        staging_cleanup.context("Remove failed plaintext staging file")?;
        Ok(())
    }

    fn update_record(&self, id: &str, update: impl FnOnce(&mut OfflineDownload)) -> Result<()> {
        self.update_record_memory(id, update)?;
        self.persist()
    }

    fn update_record_memory(
        &self,
        id: &str,
        update: impl FnOnce(&mut OfflineDownload),
    ) -> Result<()> {
        let mut records = self.records_lock();
        let record = records
            .iter_mut()
            .find(|record| record.id == id)
            .context("Download no longer exists")?;
        update(record);
        Ok(())
    }

    fn persist(&self) -> Result<()> {
        let json = serde_json::to_string(&*self.records_lock())?;
        self.cache.set_setting(DOWNLOADS_KEY, &json)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut amount = bytes as f64;
    let mut unit = 0usize;
    while amount >= 1024.0 && unit < UNITS.len() - 1 {
        amount /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[unit])
    } else {
        format!("{amount:.1} {}", UNITS[unit])
    }
}

fn load_or_create_master_key(cache: &CacheManager) -> Result<[u8; 32]> {
    if let Some(encoded) = cache.get_setting(ENCRYPTION_KEY)? {
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded)
            .context("Decode download encryption key")?;
        return bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("Saved download encryption key has the wrong size"));
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).context("Generate download encryption key")?;
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, key);
    cache.set_setting(ENCRYPTION_KEY, &encoded)?;
    Ok(key)
}

fn create_file_header(master_key: &[u8; 32], id: &str) -> Result<(Vec<u8>, [u8; 32])> {
    let mut file_key = [0u8; 32];
    let mut nonce_bytes = [0u8; 12];
    getrandom::fill(&mut file_key).context("Generate per-download encryption key")?;
    getrandom::fill(&mut nonce_bytes).context("Generate download key nonce")?;
    let cipher = ChaCha20Poly1305::new_from_slice(master_key)
        .map_err(|_| anyhow::anyhow!("Invalid download encryption key"))?;
    let wrapped_key = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: &file_key,
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| anyhow::anyhow!("Could not protect per-download encryption key"))?;

    let mut header = Vec::with_capacity(HEADER_LEN as usize);
    header.extend_from_slice(FILE_MAGIC);
    header.extend_from_slice(&0u64.to_be_bytes());
    header.extend_from_slice(&nonce_bytes);
    header.extend_from_slice(&wrapped_key);
    Ok((header, file_key))
}

fn unwrap_file_key(master_key: &[u8; 32], id: &str, header: &[u8]) -> Result<([u8; 32], u64)> {
    anyhow::ensure!(
        header.len() >= HEADER_LEN as usize && &header[..8] == FILE_MAGIC,
        "Encrypted download header is invalid"
    );
    let size = u64::from_be_bytes(header[8..16].try_into()?);
    let nonce = Nonce::from_slice(&header[16..28]);
    let cipher = ChaCha20Poly1305::new_from_slice(master_key)
        .map_err(|_| anyhow::anyhow!("Invalid download encryption key"))?;
    let unwrapped = cipher
        .decrypt(
            nonce,
            Payload {
                msg: &header[28..76],
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| anyhow::anyhow!("Download could not be decrypted"))?;
    let file_key = unwrapped
        .try_into()
        .map_err(|_| anyhow::anyhow!("Encrypted download key has the wrong size"))?;
    Ok((file_key, size))
}

fn encrypt_chunk(file_key: &[u8; 32], id: &str, index: u64, plaintext: &[u8]) -> Result<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new_from_slice(file_key)
        .map_err(|_| anyhow::anyhow!("Invalid per-download encryption key"))?;
    let nonce = chunk_nonce(index);
    cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &chunk_aad(id, index),
            },
        )
        .map_err(|_| anyhow::anyhow!("Could not encrypt download chunk"))
}

fn decrypt_chunk(file_key: &[u8; 32], id: &str, index: u64, ciphertext: &[u8]) -> Result<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new_from_slice(file_key)
        .map_err(|_| anyhow::anyhow!("Invalid per-download encryption key"))?;
    let nonce = chunk_nonce(index);
    cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: ciphertext,
                aad: &chunk_aad(id, index),
            },
        )
        .map_err(|_| anyhow::anyhow!("Encrypted download chunk is damaged"))
}

fn serve_encrypted_download(
    listener: TcpListener,
    path: PathBuf,
    master_key: [u8; 32],
    id: String,
    token: String,
    shutdown: Arc<AtomicBool>,
) {
    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                if let Err(error) =
                    serve_encrypted_request(&mut stream, &path, &master_key, &id, &token)
                {
                    log::debug!("Encrypted download playback request ended: {error:#}");
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(40));
            }
            Err(error) => {
                log::warn!("Encrypted download playback listener failed: {error}");
                break;
            }
        }
    }
}

fn serve_encrypted_request(
    stream: &mut TcpStream,
    path: &PathBuf,
    master_key: &[u8; 32],
    id: &str,
    token: &str,
) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let route = parts.next().unwrap_or_default();
    let mut range_header = None;
    let mut header_bytes = request_line.len();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        header_bytes += read;
        if read == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if header_bytes > 16 * 1024 {
            write_response(
                stream,
                "431 Request Header Fields Too Large",
                "Content-Length: 0\r\nConnection: close\r\n",
            )?;
            return Ok(());
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("range")
        {
            range_header = Some(value.trim().to_owned());
        }
    }

    if route != format!("/{token}") {
        write_response(
            stream,
            "404 Not Found",
            "Content-Length: 0\r\nConnection: close\r\n",
        )?;
        return Ok(());
    }
    if method != "GET" && method != "HEAD" {
        write_response(
            stream,
            "405 Method Not Allowed",
            "Content-Length: 0\r\nConnection: close\r\n",
        )?;
        return Ok(());
    }

    let mut file = OpenOptions::new().read(true).open(path)?;
    let mut header = [0u8; HEADER_LEN as usize];
    file.read_exact(&mut header)?;
    let (file_key, size) = unwrap_file_key(master_key, id, &header)?;
    if size == 0 {
        write_response(
            stream,
            "416 Range Not Satisfiable",
            "Content-Range: bytes */0\r\nContent-Length: 0\r\nConnection: close\r\n",
        )?;
        return Ok(());
    }
    let range = range_header
        .as_deref()
        .map(|value| parse_byte_range(value, size))
        .unwrap_or_else(|| Some((0, size - 1)));
    let Some((start, end)) = range else {
        let headers = format!("Content-Range: bytes */{size}\r\nContent-Length: 0\r\n");
        write_response(stream, "416 Range Not Satisfiable", &headers)?;
        return Ok(());
    };
    let response_size = end - start + 1;
    let status = if range_header.is_some() {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let mut headers = format!(
        "Content-Type: application/octet-stream\r\nContent-Length: {response_size}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n"
    );
    if range_header.is_some() {
        headers.push_str(&format!("Content-Range: bytes {start}-{end}/{size}\r\n"));
    }
    write_response(stream, status, &headers)?;
    if method == "HEAD" {
        return Ok(());
    }

    let first_chunk = start / CHUNK_SIZE as u64;
    let last_chunk = end / CHUNK_SIZE as u64;
    for index in first_chunk..=last_chunk {
        let plain_offset = index * CHUNK_SIZE as u64;
        let plain_len = (size - plain_offset).min(CHUNK_SIZE as u64) as usize;
        let cipher_offset = HEADER_LEN + index * (CHUNK_SIZE as u64 + TAG_SIZE as u64);
        file.seek(SeekFrom::Start(cipher_offset))?;
        let mut encrypted = vec![0u8; plain_len + TAG_SIZE];
        file.read_exact(&mut encrypted)?;
        let plaintext = decrypt_chunk(&file_key, id, index, &encrypted)?;
        let begin = start.saturating_sub(plain_offset) as usize;
        let finish = (end - plain_offset + 1).min(plain_len as u64) as usize;
        stream.write_all(&plaintext[begin..finish])?;
    }
    Ok(())
}

fn parse_byte_range(value: &str, size: u64) -> Option<(u64, u64)> {
    let Some(value) = value.strip_prefix("bytes=") else {
        return None;
    };
    let Some((start, end)) = value.split_once('-') else {
        return None;
    };
    if start.is_empty() {
        let suffix = end.parse::<u64>().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((size.saturating_sub(suffix), size - 1));
    }
    let start = start.parse::<u64>().ok()?;
    let end = if end.is_empty() {
        size - 1
    } else {
        end.parse::<u64>().ok()?.min(size - 1)
    };
    if start >= size || start > end {
        None
    } else {
        Some((start, end))
    }
}

fn remove_file_if_exists(path: &PathBuf) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("Remove {}", path.display())),
    }
}

fn write_response(stream: &mut TcpStream, status: &str, headers: &str) -> Result<()> {
    write!(stream, "HTTP/1.1 {status}\r\n{headers}\r\n")?;
    stream.flush()?;
    Ok(())
}

fn chunk_nonce(index: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&index.to_be_bytes());
    nonce
}

fn chunk_aad(id: &str, index: u64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(id.len() + 8);
    aad.extend_from_slice(id.as_bytes());
    aad.extend_from_slice(&index.to_be_bytes());
    aad
}

fn server_file_fingerprint(item: &serde_json::Value) -> Option<String> {
    let sources = item["MediaSources"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut source_versions = sources
        .iter()
        .map(|source| {
            let streams = source["MediaStreams"]
                .as_array()
                .map(|streams| {
                    streams
                        .iter()
                        .map(|stream| {
                            serde_json::json!({
                                "type": stream["Type"],
                                "index": stream["Index"],
                                "codec": stream["Codec"],
                                "bitRate": stream["BitRate"],
                                "width": stream["Width"],
                                "height": stream["Height"],
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            serde_json::json!({
                "id": source["Id"],
                "size": source["Size"],
                "path": source["Path"],
                "container": source["Container"],
                "bitrate": source["Bitrate"],
                "streams": streams,
            })
        })
        .collect::<Vec<_>>();
    source_versions.sort_by_key(serde_json::Value::to_string);

    let modified = item
        .get("DateModified")
        .or_else(|| item.get("DateLastSaved"))
        .cloned();
    let etag = item.get("Etag").or_else(|| item.get("ETag")).cloned();
    let size = item.get("Size").cloned();
    let runtime = item.get("RunTimeTicks").cloned();
    if modified.is_none() && etag.is_none() && size.is_none() && sources.is_empty() {
        return None;
    }

    let fingerprint_data = serde_json::json!({
        "id": item["Id"],
        "modified": modified,
        "etag": etag,
        "size": size,
        "runtime": runtime,
        "sources": source_versions,
    });
    Some(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&fingerprint_data).ok()?)
    ))
}

fn complete_path(directory: &PathBuf, id: &str) -> PathBuf {
    directory.join(format!("{}.cfenc", safe_file_id(id)))
}

fn partial_path(directory: &PathBuf, id: &str) -> PathBuf {
    directory.join(format!("{}.partial", safe_file_id(id)))
}

fn staging_path(directory: &PathBuf, id: &str) -> PathBuf {
    directory.join(format!("{}.staging", safe_file_id(id)))
}

fn safe_file_id(id: &str) -> String {
    if id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        id.to_owned()
    } else {
        format!("{:x}", Sha256::digest(id.as_bytes()))
    }
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_download_chunks_authenticate_and_round_trip() {
        let master_key = [3u8; 32];
        let id = "download-id";
        let (header, file_key) = create_file_header(&master_key, id).unwrap();
        let plaintext = b"private movie data";
        let encrypted = encrypt_chunk(&file_key, id, 0, plaintext).unwrap();
        assert_ne!(encrypted, plaintext);
        assert_eq!(
            decrypt_chunk(&file_key, id, 0, &encrypted).unwrap(),
            plaintext
        );
        assert!(decrypt_chunk(&file_key, "another-download", 0, &encrypted).is_err());

        let (unwrapped_key, size) = unwrap_file_key(&master_key, id, &header).unwrap();
        assert_eq!(unwrapped_key, file_key);
        assert_eq!(size, 0);
        assert!(unwrap_file_key(&[4u8; 32], id, &header).is_err());
    }

    #[test]
    fn server_file_fingerprint_tracks_file_changes_and_ignores_source_order() {
        let first = serde_json::json!({
            "Id": "movie",
            "DateModified": "2026-12-24T12:00:00Z",
            "MediaSources": [
                {"Id": "source-a", "Size": 100, "Path": "a.mkv"},
                {"Id": "source-b", "Size": 200, "Path": "b.mkv"}
            ]
        });
        let reordered = serde_json::json!({
            "Id": "movie",
            "DateModified": "2026-12-24T12:00:00Z",
            "MediaSources": [
                {"Id": "source-b", "Size": 200, "Path": "b.mkv"},
                {"Id": "source-a", "Size": 100, "Path": "a.mkv"}
            ]
        });
        let changed = serde_json::json!({
            "Id": "movie",
            "DateModified": "2026-12-24T12:00:00Z",
            "MediaSources": [
                {"Id": "source-a", "Size": 101, "Path": "a.mkv"},
                {"Id": "source-b", "Size": 200, "Path": "b.mkv"}
            ]
        });

        assert_eq!(
            server_file_fingerprint(&first),
            server_file_fingerprint(&reordered)
        );
        assert_ne!(
            server_file_fingerprint(&first),
            server_file_fingerprint(&changed)
        );
    }

    #[test]
    fn changed_server_file_requeues_download_and_removes_stale_ciphertext() {
        let directory = std::env::temp_dir().join(format!(
            "crustyfin-download-refresh-test-{}-{}",
            std::process::id(),
            now_seconds()
        ));
        let cache = Arc::new(CacheManager::new_in_memory(directory.clone()).unwrap());
        let manager = DownloadManager::new(cache).unwrap();
        let id = "outdated-download";
        manager.records_lock().push(OfflineDownload {
            id: id.to_owned(),
            server_url: "http://server.test".to_owned(),
            user_id: "user".to_owned(),
            origin_server_id: None,
            item_id: "item".to_owned(),
            title: "Old title".to_owned(),
            media_type: "Movie".to_owned(),
            series_title: None,
            season_number: None,
            episode_number: None,
            year: 0,
            resolution: String::new(),
            audio_codec: String::new(),
            duration_minutes: 0,
            total_duration_seconds: None,
            status: DownloadStatus::Complete,
            downloaded_bytes: 100,
            total_bytes: Some(100),
            file_fingerprint: Some("old-version".to_owned()),
            error: None,
            created_at: now_seconds(),
        });
        let encrypted = complete_path(&manager.download_dir, id);
        fs::write(&encrypted, b"old encrypted file").unwrap();
        let item = MediaItem {
            id: "item".to_owned(),
            title: "New title".to_owned(),
            media_type: Some("Movie".to_owned()),
            ..MediaItem::default()
        };

        assert!(
            manager
                .requeue_changed_download(id, &item, Some("new-version".to_owned()))
                .unwrap()
        );
        let refreshed = manager.find(id).unwrap();
        assert_eq!(refreshed.title, "New title");
        assert_eq!(refreshed.status, DownloadStatus::Queued);
        assert_eq!(refreshed.file_fingerprint.as_deref(), Some("new-version"));
        assert!(!encrypted.exists());

        drop(manager);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn failed_download_is_cleaned_up_and_removed_after_restart() {
        let directory = std::env::temp_dir().join(format!(
            "crustyfin-download-staging-test-{}-{}",
            std::process::id(),
            now_seconds()
        ));
        let cache = Arc::new(CacheManager::new_in_memory(directory.clone()).unwrap());
        let manager = DownloadManager::new(cache.clone()).unwrap();
        let id = "staging-cleanup-test";
        manager.records_lock().push(OfflineDownload {
            id: id.to_owned(),
            server_url: "http://server.test".to_owned(),
            user_id: "user".to_owned(),
            origin_server_id: None,
            item_id: "item".to_owned(),
            title: "Movie".to_owned(),
            media_type: "Movie".to_owned(),
            series_title: None,
            season_number: None,
            episode_number: None,
            year: 0,
            resolution: String::new(),
            audio_codec: String::new(),
            duration_minutes: 0,
            total_duration_seconds: None,
            status: DownloadStatus::Downloading,
            downloaded_bytes: 0,
            total_bytes: None,
            file_fingerprint: None,
            error: None,
            created_at: now_seconds(),
        });
        let staging = staging_path(&manager.download_dir, id);
        let partial = partial_path(&manager.download_dir, id);
        fs::write(&staging, b"temporary plaintext").unwrap();
        fs::write(&partial, b"partial ciphertext").unwrap();

        manager.fail(id, "test failure".to_owned()).unwrap();

        assert!(!staging.exists());
        assert!(!partial.exists());
        assert_eq!(manager.find(id).unwrap().status, DownloadStatus::Failed);
        fs::write(&staging, b"stale plaintext").unwrap();
        fs::write(&partial, b"stale encrypted partial").unwrap();
        let complete = complete_path(&manager.download_dir, id);
        fs::write(&complete, b"orphaned encrypted file").unwrap();
        drop(manager);

        let manager = DownloadManager::new(cache).unwrap();
        assert!(manager.find(id).is_none());
        assert!(!staging.exists());
        assert!(!partial.exists());
        assert!(!complete.exists());
        drop(manager);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn local_playback_decrypts_only_requested_byte_ranges() {
        let master_key = [7u8; 32];
        let id = "range-test-download";
        let token = "private-playback-route";
        let plaintext: Vec<u8> = (0..CHUNK_SIZE + 32)
            .map(|index| (index.wrapping_mul(17) % 251) as u8)
            .collect();
        let (mut header, file_key) = create_file_header(&master_key, id).unwrap();
        header[8..16].copy_from_slice(&(plaintext.len() as u64).to_be_bytes());
        let directory = std::env::temp_dir().join(format!(
            "crustyfin-download-range-test-{}-{}",
            std::process::id(),
            now_seconds()
        ));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("encrypted.cfenc");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&header).unwrap();
        for (index, chunk) in plaintext.chunks(CHUNK_SIZE).enumerate() {
            file.write_all(&encrypt_chunk(&file_key, id, index as u64, chunk).unwrap())
                .unwrap();
        }
        drop(file);

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = shutdown.clone();
        let thread_path = path.clone();
        let server = thread::spawn(move || {
            serve_encrypted_download(
                listener,
                thread_path,
                master_key,
                id.to_owned(),
                token.to_owned(),
                thread_shutdown,
            );
        });

        let start = CHUNK_SIZE as u64 - 2;
        let end = CHUNK_SIZE as u64 + 7;
        let mut client = TcpStream::connect(address).unwrap();
        write!(
            client,
            "GET /{token} HTTP/1.1\r\nHost: localhost\r\nRange: bytes={start}-{end}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).unwrap();
        let separator = response
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .unwrap()
            + 4;
        assert!(response[..separator].starts_with(b"HTTP/1.1 206 Partial Content\r\n"));
        assert_eq!(
            &response[separator..],
            &plaintext[start as usize..=end as usize]
        );

        shutdown.store(true, Ordering::Relaxed);
        server.join().unwrap();
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn download_ids_are_profile_and_server_scoped() {
        let id = DownloadManager::id_for("https://server.test/", "user-a", "item");
        assert_eq!(
            id,
            DownloadManager::id_for("https://server.test", "user-a", "item")
        );
        assert_ne!(
            id,
            DownloadManager::id_for("https://server.test", "user-b", "item")
        );
        assert_ne!(
            id,
            DownloadManager::id_for("https://other.test", "user-a", "item")
        );
    }
}
