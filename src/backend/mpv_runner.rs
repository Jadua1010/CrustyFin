use anyhow::{Context, Result, bail};
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, USER_AGENT};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::app_updater::{
    GhReleaseAsset, GhReleaseResponse, app_user_agent, configure_hidden_command, is_newer_semver,
    read_body_capped, release_download_client, validate_release_asset_url,
};
use super::models::MpvEngineSettings;

const MPV_LATEST_RELEASE_API: &str = "https://api.github.com/repos/mpv-player/mpv/releases/latest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MpvInstallSource {
    Managed,
    Bundled,
    System,
    NotFound,
}

impl MpvInstallSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Managed => "Managed",
            Self::Bundled => "Bundled",
            Self::System => "System",
            Self::NotFound => "Not Installed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MpvLocalStatus {
    pub path: Option<String>,
    pub source: MpvInstallSource,
    pub version: Option<String>,
    pub managed_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedSystemPlayer {
    pub id: String,
    pub name: String,
    pub path: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct InbuiltLibMpvStatus {
    pub available: bool,
    pub path: Option<String>,
    pub source: MpvInstallSource,
    pub version: Option<String>,
    pub managed_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct MpvReleaseInfo {
    pub tag_name: String,
    pub asset_name: String,
    pub download_url: String,
    pub size_bytes: Option<u64>,
}

pub fn managed_mpv_dir() -> PathBuf {
    crate::backend::cache::default_cache_dir().join("bin")
}

fn find_managed_mpv_binary() -> Option<String> {
    let dir = managed_mpv_dir();
    #[cfg(target_os = "windows")]
    let candidates = [dir.join("mpv.exe")];
    #[cfg(target_os = "macos")]
    let candidates = [
        dir.join("mpv.app").join("Contents").join("MacOS").join("mpv"),
        dir.join("mpv"),
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let candidates = [dir.join("mpv")];

    for c in candidates {
        if c.exists() {
            return Some(c.to_string_lossy().into_owned());
        }
    }
    None
}

fn find_bundled_mpv_binary() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;

    #[cfg(target_os = "windows")]
    {
        let sidecar = dir.join("mpv.exe");
        if sidecar.exists() {
            return Some(sidecar.to_string_lossy().into_owned());
        }
    }
    #[cfg(target_os = "macos")]
    {
        let sidecar = dir.join("mpv");
        if sidecar.exists() {
            return Some(sidecar.to_string_lossy().into_owned());
        }
        if let Some(contents_dir) = dir.parent() {
            let bundled_app = contents_dir
                .join("Resources")
                .join("mpv.app")
                .join("Contents")
                .join("MacOS")
                .join("mpv");
            if bundled_app.exists() {
                return Some(bundled_app.to_string_lossy().into_owned());
            }
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let sidecar = dir.join("mpv");
        if sidecar.exists() {
            return Some(sidecar.to_string_lossy().into_owned());
        }
    }

    None
}

fn find_system_mpv_binary() -> Option<String> {
    #[cfg(target_os = "windows")]
    let candidates = [
        r"C:\Program Files\MPV Player\mpv.exe",
        r"C:\Program Files (x86)\mpv-x86_64-pc-windows-msvc\mpv.exe",
        r"C:\Program Files\mpv\mpv.exe",
        r"C:\mpv\mpv.exe",
    ];
    #[cfg(target_os = "macos")]
    let candidates = [
        "/opt/homebrew/bin/mpv",
        "/usr/local/bin/mpv",
        "/Applications/mpv.app/Contents/MacOS/mpv",
        "/opt/local/bin/mpv",
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let candidates = ["/usr/bin/mpv", "/usr/local/bin/mpv"];

    for c in candidates {
        if Path::new(c).exists() {
            return Some(c.to_string());
        }
    }

    let mut cmd = Command::new("mpv");
    cmd.arg("--version");
    configure_hidden_command(&mut cmd);
    if let Ok(output) = cmd.output()
        && output.status.success() {
            return Some("mpv".to_string());
        }

    None
}

pub fn detect_system_players() -> Vec<DetectedSystemPlayer> {
    let mut found = Vec::new();

    if let Some(mpv_path) = find_mpv_binary() {
        let ver = probe_mpv_version(&mpv_path);
        found.push(DetectedSystemPlayer {
            id: "mpv".to_string(),
            name: "MPV Player".to_string(),
            path: mpv_path,
            version: ver,
        });
    }

    #[cfg(target_os = "windows")]
    {
        let extra: [(&str, &str, &[&str]); 3] = [
            (
                "vlc",
                "VLC Media Player",
                &[
                    r"C:\Program Files\VideoLAN\VLC\vlc.exe",
                    r"C:\Program Files (x86)\VideoLAN\VLC\vlc.exe",
                ],
            ),
            (
                "mpc-hc",
                "MPC-HC",
                &[
                    r"C:\Program Files\MPC-HC\mpc-hc64.exe",
                    r"C:\Program Files (x86)\MPC-HC\mpc-hc.exe",
                    r"C:\Program Files\K-Lite Codec Pack\MPC-HC64\mpc-hc64.exe",
                ],
            ),
            (
                "potplayer",
                "PotPlayer",
                &[
                    r"C:\Program Files\DAUM\PotPlayer\PotPlayerMini64.exe",
                    r"C:\Program Files (x86)\DAUM\PotPlayer\PotPlayerMini.exe",
                ],
            ),
        ];
        for (id, name, paths) in extra {
            if let Some(p) = paths.iter().find(|p| Path::new(p).exists()) {
                found.push(DetectedSystemPlayer {
                    id: id.to_string(),
                    name: name.to_string(),
                    path: (*p).to_string(),
                    version: None,
                });
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        let extra: [(&str, &str, &[&str]); 3] = [
            (
                "iina",
                "IINA",
                &[
                    "/Applications/IINA.app/Contents/MacOS/iina-cli",
                    "/Applications/IINA.app",
                ],
            ),
            (
                "vlc",
                "VLC Media Player",
                &[
                    "/Applications/VLC.app/Contents/MacOS/VLC",
                    "/Applications/VLC.app",
                ],
            ),
            (
                "quicktime",
                "QuickTime Player",
                &["/System/Applications/QuickTime Player.app"],
            ),
        ];
        for (id, name, paths) in extra {
            if let Some(p) = paths.iter().find(|p| Path::new(p).exists()) {
                found.push(DetectedSystemPlayer {
                    id: id.to_string(),
                    name: name.to_string(),
                    path: (*p).to_string(),
                    version: None,
                });
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for (id, name, bin) in [
            ("vlc", "VLC Media Player", "vlc"),
            ("celluloid", "Celluloid", "celluloid"),
            ("smplayer", "SMPlayer", "smplayer"),
        ] {
            let mut cmd = Command::new("which");
            cmd.arg(bin);
            configure_hidden_command(&mut cmd);
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !p.is_empty() {
                        found.push(DetectedSystemPlayer {
                            id: id.to_string(),
                            name: name.to_string(),
                            path: p,
                            version: None,
                        });
                    }
                }
            }
        }
    }

    found
}

pub fn find_libmpv_library() -> Option<(PathBuf, MpvInstallSource)> {
    let dir = managed_mpv_dir();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));

    #[cfg(target_os = "windows")]
    {
        let managed = dir.join("libmpv-2.dll");
        if managed.exists() {
            return Some((managed, MpvInstallSource::Managed));
        }
        if let Some(ed) = exe_dir.as_ref() {
            let bundled = ed.join("libmpv-2.dll");
            if bundled.exists() {
                return Some((bundled, MpvInstallSource::Bundled));
            }
        }
        for sys in [
            r"C:\Program Files\MPV Player\libmpv-2.dll",
            r"C:\Program Files\mpv\libmpv-2.dll",
            r"C:\mpv\libmpv-2.dll",
        ] {
            let p = PathBuf::from(sys);
            if p.exists() {
                return Some((p, MpvInstallSource::System));
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        for name in ["libmpv.2.dylib", "libmpv.dylib"] {
            let m = dir.join(name);
            if m.exists() {
                return Some((m, MpvInstallSource::Managed));
            }
        }
        if let Some(ed) = exe_dir.as_ref() {
            for name in ["libmpv.2.dylib", "libmpv.dylib"] {
                let b = ed.join(name);
                if b.exists() {
                    return Some((b, MpvInstallSource::Bundled));
                }
            }
            if let Some(contents) = ed.parent() {
                let fw = contents.join("Frameworks").join("libmpv.2.dylib");
                if fw.exists() {
                    return Some((fw, MpvInstallSource::Bundled));
                }
            }
        }
        for sys in [
            "/opt/homebrew/lib/libmpv.2.dylib",
            "/opt/homebrew/lib/libmpv.dylib",
            "/opt/homebrew/opt/mpv/lib/libmpv.2.dylib",
            "/usr/local/lib/libmpv.2.dylib",
            "/usr/local/lib/libmpv.dylib",
            "/usr/local/opt/mpv/lib/libmpv.2.dylib",
            "/Applications/IINA.app/Contents/Frameworks/libmpv.2.dylib",
        ] {
            let p = PathBuf::from(sys);
            if p.exists() {
                return Some((p, MpvInstallSource::System));
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for name in ["libmpv.so.2", "libmpv.so"] {
            let m = dir.join(name);
            if m.exists() {
                return Some((m, MpvInstallSource::Managed));
            }
            if let Some(ed) = exe_dir.as_ref() {
                let b = ed.join(name);
                if b.exists() {
                    return Some((b, MpvInstallSource::Bundled));
                }
            }
        }
        for sys in [
            "/usr/lib/libmpv.so.2",
            "/usr/lib/x86_64-linux-gnu/libmpv.so.2",
            "/usr/lib/aarch64-linux-gnu/libmpv.so.2",
            "/usr/local/lib/libmpv.so.2",
        ] {
            let p = PathBuf::from(sys);
            if p.exists() {
                return Some((p, MpvInstallSource::System));
            }
        }
    }

    None
}

pub fn detect_libmpv_status() -> InbuiltLibMpvStatus {
    let managed_dir = managed_mpv_dir();
    let version_marker = std::fs::read_to_string(managed_dir.join(".libmpv-version"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some((path, source)) = find_libmpv_library() {
        let ver = if source == MpvInstallSource::Managed {
            version_marker.or_else(|| find_mpv_binary().and_then(|b| probe_mpv_version(&b)))
        } else {
            find_mpv_binary().and_then(|b| probe_mpv_version(&b))
        };
        return InbuiltLibMpvStatus {
            available: true,
            path: Some(path.to_string_lossy().into_owned()),
            source,
            version: ver,
            managed_dir,
        };
    }

    InbuiltLibMpvStatus {
        available: false,
        path: None,
        source: MpvInstallSource::NotFound,
        version: None,
        managed_dir,
    }
}

pub fn find_mpv_binary() -> Option<String> {
    find_managed_mpv_binary()
        .or_else(find_bundled_mpv_binary)
        .or_else(find_system_mpv_binary)
}

fn parse_mpv_version_line(stdout: &str) -> Option<String> {
    let first = stdout.lines().next()?.trim();
    if first.is_empty() {
        return None;
    }
    for tok in first.split_whitespace() {
        let cleaned = tok.trim_start_matches(['v', 'V']);
        if cleaned.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
            && cleaned.contains('.')
        {
            return Some(format!("v{}", cleaned));
        }
    }
    Some(first.chars().take(40).collect())
}

pub fn probe_mpv_version(bin: &str) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.arg("--version");
    configure_hidden_command(&mut cmd);
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_mpv_version_line(&String::from_utf8_lossy(&output.stdout))
}

pub fn detect_mpv_status() -> MpvLocalStatus {
    let managed_dir = managed_mpv_dir();
    if let Some(path) = find_managed_mpv_binary() {
        let version = probe_mpv_version(&path);
        return MpvLocalStatus {
            path: Some(path),
            source: MpvInstallSource::Managed,
            version,
            managed_dir,
        };
    }
    if let Some(path) = find_bundled_mpv_binary() {
        let version = probe_mpv_version(&path);
        return MpvLocalStatus {
            path: Some(path),
            source: MpvInstallSource::Bundled,
            version,
            managed_dir,
        };
    }
    if let Some(path) = find_system_mpv_binary() {
        let version = probe_mpv_version(&path);
        return MpvLocalStatus {
            path: Some(path),
            source: MpvInstallSource::System,
            version,
            managed_dir,
        };
    }

    MpvLocalStatus {
        path: None,
        source: MpvInstallSource::NotFound,
        version: None,
        managed_dir,
    }
}

fn pick_mpv_release_asset(assets: &[GhReleaseAsset]) -> Option<&GhReleaseAsset> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        assets.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.starts_with("mpv-")
                && l.contains("x86_64-pc-windows-msvc")
                && !l.contains("pdb")
                && l.ends_with(".zip")
        })
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        assets.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.starts_with("mpv-")
                && l.contains("aarch64-pc-windows-msvc")
                && !l.contains("pdb")
                && l.ends_with(".zip")
        })
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        assets
            .iter()
            .find(|a| {
                let l = a.name.to_ascii_lowercase();
                l.starts_with("mpv-") && l.contains("macos-15-arm") && l.ends_with(".zip")
            })
            .or_else(|| {
                assets.iter().find(|a| {
                    let l = a.name.to_ascii_lowercase();
                    l.starts_with("mpv-")
                        && l.contains("macos-")
                        && l.contains("-arm")
                        && l.ends_with(".zip")
                })
            })
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        assets
            .iter()
            .find(|a| {
                let l = a.name.to_ascii_lowercase();
                l.starts_with("mpv-") && l.contains("macos-15-intel") && l.ends_with(".zip")
            })
            .or_else(|| {
                assets.iter().find(|a| {
                    let l = a.name.to_ascii_lowercase();
                    l.starts_with("mpv-")
                        && l.contains("macos-")
                        && l.contains("-intel")
                        && l.ends_with(".zip")
                })
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = assets;
        None
    }
}

pub async fn check_latest_libmpv_release() -> Result<MpvReleaseInfo> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(app_user_agent()));
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );

    let client = crate::http::build_reqwest_client(Some(std::time::Duration::from_secs(15)));
    let resp = client
        .get(MPV_LATEST_RELEASE_API)
        .headers(headers)
        .send()
        .await
        .context("Failed reaching mpv-player/mpv on GitHub")?;

    if !resp.status().is_success() {
        bail!("GitHub libmpv release check failed (HTTP {})", resp.status());
    }

    let release: GhReleaseResponse = resp
        .json()
        .await
        .context("Invalid libmpv release metadata JSON")?;

    #[cfg(target_os = "windows")]
    let asset = pick_libmpv_windows_asset(&release.assets)
        .context("No compatible official libmpv package found for Windows")?;

    #[cfg(not(target_os = "windows"))]
    let asset = pick_mpv_release_asset(&release.assets)
        .context("No compatible official MPV archive found")?;

    Ok(MpvReleaseInfo {
        tag_name: release.tag_name,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        size_bytes: asset.size,
    })
}

#[cfg(target_os = "windows")]
fn pick_libmpv_windows_asset(assets: &[GhReleaseAsset]) -> Option<&GhReleaseAsset> {
    #[cfg(target_arch = "x86_64")]
    let arch = "x86_64-w64-mingw32";
    #[cfg(target_arch = "aarch64")]
    let arch = "aarch64-w64-mingw32";
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let arch = "x86_64-w64-mingw32";

    assets
        .iter()
        .find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.starts_with("libmpv-") && l.contains(arch) && l.contains("-lgpl") && l.ends_with(".zip")
        })
        .or_else(|| {
            assets.iter().find(|a| {
                let l = a.name.to_ascii_lowercase();
                l.starts_with("libmpv-") && l.contains(arch) && l.ends_with(".zip")
            })
        })
}

/// Hard ceiling for an mpv / libmpv release archive (current assets are ~30-70 MB).
const MAX_MPV_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

/// Download a GitHub release asset: https GitHub hosts only (every redirect hop included) and the
/// body is never buffered past the size GitHub advertised or [`MAX_MPV_ARCHIVE_BYTES`].
async fn download_release_archive(release: &MpvReleaseInfo, what: &str) -> Result<Vec<u8>> {
    let url = validate_release_asset_url(&release.download_url)?;
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(app_user_agent()));
    let resp = release_download_client(std::time::Duration::from_secs(300))
        .get(&url)
        .headers(headers)
        .send()
        .await
        .with_context(|| format!("Failed downloading {}", what))?;
    if !resp.status().is_success() {
        bail!("{} download failed (HTTP {})", what, resp.status());
    }
    let cap = release
        .size_bytes
        .filter(|n| *n > 0)
        .map_or(MAX_MPV_ARCHIVE_BYTES, |n| n.min(MAX_MPV_ARCHIVE_BYTES));
    read_body_capped(resp, cap, what).await
}

/// True when `head` (the first bytes of a file) is a PE image flagged as a DLL.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_pe_dll_image(head: &[u8]) -> bool {
    const IMAGE_FILE_DLL: u16 = 0x2000;
    if head.len() < 0x40 || &head[..2] != b"MZ" {
        return false;
    }
    let pe = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]) as usize;
    let Some(coff_end) = pe.checked_add(24) else {
        return false;
    };
    if head.len() < coff_end || &head[pe..pe + 4] != b"PE\0\0" {
        return false;
    }
    let characteristics = u16::from_le_bytes([head[pe + 22], head[pe + 23]]);
    characteristics & IMAGE_FILE_DLL != 0
}

/// Move a fully written and verified `staged` file over `dest` without ever leaving `dest`
/// truncated. If `dest` is in use (a loaded DLL or running exe can be renamed but not replaced on
/// Windows) it is moved aside to `<dest>.old` first; the new file takes effect on next load.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn replace_file_atomically(staged: &Path, dest: &Path) -> Result<()> {
    if std::fs::rename(staged, dest).is_ok() {
        return Ok(());
    }
    let mut old = dest.as_os_str().to_owned();
    old.push(".old");
    let old = PathBuf::from(old);
    let _ = std::fs::remove_file(&old);
    if dest.exists() {
        std::fs::rename(dest, &old).with_context(|| {
            format!("Failed replacing {} (close any player using it and retry)", dest.display())
        })?;
    }
    if let Err(e) = std::fs::rename(staged, dest) {
        // Put the previous file back so the player keeps working.
        let _ = std::fs::rename(&old, dest);
        return Err(e).with_context(|| format!("Failed installing {}", dest.display()));
    }
    Ok(())
}

pub async fn install_or_update_libmpv(release: &MpvReleaseInfo) -> Result<InbuiltLibMpvStatus> {
    #[cfg(target_os = "windows")]
    {
        let bytes = download_release_archive(release, "official libmpv package").await?;
        let cursor = std::io::Cursor::new(bytes.as_slice());
        let mut archive = zip::ZipArchive::new(cursor).context("Invalid libmpv zip archive")?;

        let target_dir = managed_mpv_dir();
        std::fs::create_dir_all(&target_dir)?;
        let out_path = target_dir.join("libmpv-2.dll");
        let part_path = target_dir.join("libmpv-2.dll.part");
        let mut extracted_dll = false;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name().to_string();
            if name.eq_ignore_ascii_case("libmpv-2.dll") || name.ends_with("/libmpv-2.dll") {
                const MAX_LIBMPV_BYTES: u64 = 256 * 1024 * 1024;
                let staged = (|| -> Result<()> {
                    let mut f = std::fs::File::create(&part_path)
                        .with_context(|| format!("Failed writing {}", part_path.display()))?;
                    let mut limited = (&mut entry).take(MAX_LIBMPV_BYTES + 1);
                    let copied = std::io::copy(&mut limited, &mut f)?;
                    if copied > MAX_LIBMPV_BYTES {
                        bail!("libmpv archive entry exceeds size safety limit");
                    }
                    f.sync_all()?;
                    drop(f);
                    let mut head = vec![0u8; 4096];
                    let n = std::fs::File::open(&part_path)?.read(&mut head)?;
                    if !is_pe_dll_image(&head[..n]) {
                        bail!("Downloaded libmpv-2.dll is not a valid Windows DLL");
                    }
                    Ok(())
                })();
                if let Err(e) = staged {
                    let _ = std::fs::remove_file(&part_path);
                    return Err(e);
                }
                if let Err(e) = replace_file_atomically(&part_path, &out_path) {
                    let _ = std::fs::remove_file(&part_path);
                    return Err(e);
                }
                extracted_dll = true;
                break;
            }
        }
        if !extracted_dll {
            bail!("Official archive did not contain libmpv-2.dll");
        }
        let _ = std::fs::write(target_dir.join(".libmpv-version"), &release.tag_name);
        Ok(detect_libmpv_status())
    }

    #[cfg(target_os = "macos")]
    {
        let brew = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
            .into_iter()
            .find(|p| Path::new(p).exists())
            .map(str::to_string)
            .unwrap_or_else(|| "brew".to_string());
        let brew_clone = brew.clone();
        let out = tokio::task::spawn_blocking(move || {
            let res = Command::new(&brew_clone).args(["install", "mpv"]).output()?;
            if !res.status.success() {
                let _ = Command::new(&brew_clone).args(["upgrade", "mpv"]).output();
            }
            Ok::<_, std::io::Error>(res)
        })
        .await
        .context("Failed waiting for Homebrew libmpv task")?
        .context("Failed invoking Homebrew (`brew install mpv`) for libmpv")?;
        let _ = out;
        let status = detect_libmpv_status();
        if !status.available {
            bail!(
                "Could not locate libmpv.2.dylib after Homebrew step. Install via `brew install mpv` in Terminal."
            );
        }
        let _ = std::fs::write(managed_mpv_dir().join(".libmpv-version"), &release.tag_name);
        return Ok(status);
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = release;
        bail!("Install `libmpv` via your system package manager (e.g. `sudo apt install libmpv2`).")
    }
}

pub fn mpv_update_available(status: &MpvLocalStatus, latest: &MpvReleaseInfo) -> bool {
    match status.version.as_deref() {
        Some(local) => is_newer_semver(&latest.tag_name, local),
        None => true,
    }
}

pub async fn check_latest_mpv_release() -> Result<MpvReleaseInfo> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(app_user_agent()));
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );

    let client = crate::http::build_reqwest_client(Some(std::time::Duration::from_secs(15)));
    let resp = client
        .get(MPV_LATEST_RELEASE_API)
        .headers(headers)
        .send()
        .await
        .context("Failed reaching mpv-player/mpv on GitHub")?;

    if !resp.status().is_success() {
        bail!("GitHub MPV release check failed (HTTP {})", resp.status());
    }

    let release: GhReleaseResponse = resp
        .json()
        .await
        .context("Invalid MPV release metadata JSON")?;
    let asset = pick_mpv_release_asset(&release.assets)
        .context("No compatible MPV archive found for this OS/architecture")?;

    Ok(MpvReleaseInfo {
        tag_name: release.tag_name,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        size_bytes: asset.size,
    })
}

pub async fn install_or_update_mpv(release: &MpvReleaseInfo) -> Result<MpvLocalStatus> {
    let bytes = download_release_archive(release, "MPV archive").await?;
    let cache_root = crate::backend::cache::default_cache_dir();
    let tmp_dir = cache_root.join("mpv_tmp");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir)?;

    let safe_name = Path::new(&release.asset_name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .context("Invalid MPV release asset filename")?;
    let archive_path = tmp_dir.join(safe_name);
    std::fs::write(&archive_path, &bytes)?;

    let install_res = {
        #[cfg(target_os = "windows")]
        {
            install_windows_mpv_zip(&archive_path, &tmp_dir)
        }
        #[cfg(target_os = "macos")]
        {
            install_macos_mpv_zip(&archive_path, &tmp_dir)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Err(anyhow::anyhow!(
                "Managed MPV installation is not configured for this OS; install `mpv` via your package manager."
            ))
        }
    };

    let _ = std::fs::remove_dir_all(&tmp_dir);
    install_res?;
    Ok(detect_mpv_status())
}

#[cfg(target_os = "windows")]
fn install_windows_mpv_zip(zip_path: &Path, tmp_dir: &Path) -> Result<()> {
    const MAX_ZIP_EXTRACT_BYTES: u64 = 512 * 1024 * 1024;
    let staging = tmp_dir.join("extracted");
    std::fs::create_dir_all(&staging)?;

    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file).context("Invalid Windows MPV zip archive")?;
    let mut remaining_budget = MAX_ZIP_EXTRACT_BYTES;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out = staging.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut f = std::fs::File::create(&out)?;
            let cap = remaining_budget;
            let mut limited = (&mut entry).take(cap.saturating_add(1));
            let copied = std::io::copy(&mut limited, &mut f)?;
            if copied > cap {
                bail!("MPV zip archive uncompressed size exceeds safety limit");
            }
            remaining_budget = remaining_budget.saturating_sub(copied);
        }
    }

    let staged_mpv = staging.join("mpv.exe");
    if !staged_mpv.exists() {
        bail!("Extracted archive is missing mpv.exe");
    }

    let target_dir = managed_mpv_dir();
    std::fs::create_dir_all(&target_dir)?;

    for entry in std::fs::read_dir(&staging)? {
        let entry = entry?;
        let src = entry.path();
        let dst = target_dir.join(entry.file_name());
        if src.is_file() {
            // Copy next to the destination first so a failed or interrupted update never leaves a
            // truncated mpv.exe / DLL behind; then swap it in.
            let mut part = dst.as_os_str().to_owned();
            part.push(".part");
            let part = PathBuf::from(part);
            let res = std::fs::copy(&src, &part)
                .with_context(|| format!("Failed writing {}", part.display()))
                .and_then(|_| replace_file_atomically(&part, &dst));
            if let Err(e) = res {
                let _ = std::fs::remove_file(&part);
                return Err(e).with_context(|| {
                    format!(
                        "Failed updating {} (close any running MPV player window and retry)",
                        dst.display()
                    )
                });
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn install_macos_mpv_zip(zip_path: &Path, tmp_dir: &Path) -> Result<()> {
    let staging = tmp_dir.join("extracted");
    std::fs::create_dir_all(&staging)?;

    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file).context("Invalid macOS MPV zip archive")?;
    let mut tar_gz_path: Option<PathBuf> = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        if rel
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.ends_with(".tar.gz"))
            .unwrap_or(false)
        {
            const MAX_MAC_MPV_BYTES: u64 = 512 * 1024 * 1024;
            let out = tmp_dir.join(rel.file_name().unwrap());
            let mut f = std::fs::File::create(&out)?;
            let mut limited = (&mut entry).take(MAX_MAC_MPV_BYTES + 1);
            let copied = std::io::copy(&mut limited, &mut f)?;
            if copied > MAX_MAC_MPV_BYTES {
                bail!("macOS MPV tarball exceeds size safety limit");
            }
            tar_gz_path = Some(out);
            break;
        }
    }

    let tar_path = tar_gz_path.context("macOS MPV zip did not contain mpv.tar.gz")?;
    let tar_status = Command::new("tar")
        .args(["-xzf"])
        .arg(&tar_path)
        .arg("-C")
        .arg(&staging)
        .status()
        .context("Failed executing tar to unpack mpv.app")?;
    if !tar_status.success() {
        bail!("tar failed with {}", tar_status);
    }

    let staged_app = staging.join("mpv.app");
    if !staged_app.exists() {
        bail!("Unpacked MPV tarball did not contain mpv.app");
    }
    let verify_status = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&staged_app)
        .status();
    if !verify_status.map(|s| s.success()).unwrap_or(false) {
        log::warn!("Downloaded macOS mpv.app is unsigned or failed strict codesign check; leaving quarantine intact");
    }

    let target_dir = managed_mpv_dir();
    std::fs::create_dir_all(&target_dir)?;
    let dest_app = target_dir.join("mpv.app");
    if dest_app.exists() {
        std::fs::remove_dir_all(&dest_app).context("Failed removing previous managed mpv.app")?;
    }

    let ditto_status = Command::new("ditto")
        .arg(&staged_app)
        .arg(&dest_app)
        .status()
        .context("Failed copying mpv.app into Application Support")?;
    if !ditto_status.success() {
        bail!("ditto copy failed with {}", ditto_status);
    }

    Ok(())
}

#[derive(Debug)]
pub struct ExternalPlayerLaunch {
    pub player_id: String,
    pub message: String,
    pub child: Option<std::process::Child>,
    pub ipc_path: Option<String>,
    pub start_seconds: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ExternalMpvIpcState {
    pub position_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub paused: Option<bool>,
    pub eof_reached: bool,
}

const MPV_IPC_BATCH: &[u8] = b"{\"command\":[\"get_property\",\"time-pos\"],\"request_id\":1}\n\
{\"command\":[\"get_property\",\"pause\"],\"request_id\":2}\n\
{\"command\":[\"get_property\",\"duration\"],\"request_id\":3}\n\
{\"command\":[\"get_property\",\"eof-reached\"],\"request_id\":4}\n";

pub fn parse_mpv_ipc_response_line(line: &str, out: &mut ExternalMpvIpcState) -> Option<u8> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let req_id = v.get("request_id")?.as_u64()?;
    if !(1..=4).contains(&req_id) {
        return None;
    }
    let ok = v
        .get("error")
        .and_then(|e| e.as_str())
        .map(|s| s == "success")
        .unwrap_or(false);
    if ok {
        match req_id {
            1 => {
                if let Some(pos) = v.get("data").and_then(|d| d.as_f64()).filter(|p| p.is_finite()) {
                    out.position_secs = Some(pos.max(0.0));
                }
            }
            2 => {
                if let Some(paused) = v.get("data").and_then(|d| d.as_bool()) {
                    out.paused = Some(paused);
                }
            }
            3 => {
                if let Some(dur) = v.get("data").and_then(|d| d.as_f64()).filter(|d| d.is_finite()) {
                    out.duration_secs = Some(dur.max(0.0));
                }
            }
            4 => {
                if let Some(eof) = v.get("data").and_then(|d| d.as_bool()) {
                    out.eof_reached = eof;
                }
            }
            _ => {}
        }
    }
    Some(req_id as u8)
}

fn query_mpv_ipc_over_rw<R, W>(mut writer: W, reader: R) -> std::io::Result<ExternalMpvIpcState>
where
    W: std::io::Write,
    R: std::io::Read,
{
    use std::io::BufRead;

    writer.write_all(MPV_IPC_BATCH)?;
    writer.flush()?;

    let mut state = ExternalMpvIpcState::default();
    let mut seen_mask: u8 = 0;
    let mut buf_reader = std::io::BufReader::new(reader);
    let mut line = String::new();

    for _ in 0..64 {
        line.clear();
        let n = buf_reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        if let Some(id) = parse_mpv_ipc_response_line(&line, &mut state) {
            seen_mask |= 1 << (id - 1);
            if seen_mask == 0b1111 {
                break;
            }
        }
    }
    Ok(state)
}

pub fn query_mpv_ipc_state(ipc_path: &str) -> std::io::Result<ExternalMpvIpcState> {
    #[cfg(target_os = "windows")]
    {
        const ERROR_PIPE_BUSY: i32 = 231;
        let mut last_err = None;
        for _ in 0..3 {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(ipc_path)
            {
                Ok(pipe) => return query_mpv_ipc_over_rw(&pipe, &pipe),
                Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                    last_err = Some(err);
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(err) => return Err(err),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::TimedOut, "MPV IPC pipe busy")
        }))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let stream = std::os::unix::net::UnixStream::connect(ipc_path)?;
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(250)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(250)));
        query_mpv_ipc_over_rw(&stream, &stream)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_external_player(
    settings: &MpvEngineSettings,
    stream_url: &str,
    title: &str,
    start_seconds: Option<u64>,
    token: Option<&str>,
    audio_id: Option<&str>,
    subtitle_id: Option<&str>,
    audio_lang: Option<&str>,
    subtitle_lang: Option<&str>,
    external_subtitles: &[crate::backend::inbuilt_player::ExternalSubtitle],
) -> std::result::Result<ExternalPlayerLaunch, String> {
    let pref = settings.external_player_id.trim();
    let base_start = start_seconds.unwrap_or(0);
    if pref.eq_ignore_ascii_case("custom") {
        let custom = settings.custom_player_path.trim();
        if custom.is_empty() {
            return Err("Custom external player path is empty. Set it in Settings -> MPV Engine.".to_string());
        }
        let lower = custom.to_ascii_lowercase();
        if lower.ends_with("mpv.exe") || lower.ends_with("/mpv") || lower == "mpv" {
            return spawn_mpv_at(
                custom,
                stream_url,
                title,
                start_seconds,
                Some(&settings.hwdec),
                token,
                audio_id,
                subtitle_id,
                audio_lang,
                subtitle_lang,
                Some(&settings.cache_size),
                Some(settings.audio_passthrough),
                external_subtitles,
            );
        }
        let clean = custom.trim().trim_matches('"').trim_matches('\'');
        let path = std::path::Path::new(clean);
        if !path.is_file() {
            return Err(format!(
                "Configured custom player executable does not exist: {}",
                clean
            ));
        }
        let parsed = url::Url::parse(stream_url.trim())
            .map_err(|_| "Invalid playback stream URL".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err("Unsupported stream URL scheme for external player".to_string());
        }
        let mut cmd = Command::new(path);
        cmd.arg(parsed.as_str());
        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed launching custom player ({}): {:#}", custom, e))?;
        return Ok(ExternalPlayerLaunch {
            player_id: "custom".to_string(),
            message: format!("Launched custom player {}", custom),
            child: Some(child),
            ipc_path: None,
            start_seconds: base_start,
        });
    }

    let detected = detect_system_players();
    let chosen = if pref.is_empty() || pref.eq_ignore_ascii_case("auto") {
        detected.first().cloned()
    } else {
        detected
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(pref))
            .cloned()
            .or_else(|| detected.first().cloned())
    };

    let Some(player) = chosen else {
        return Err(
            "No system media player found (checked MPV, VLC, MPC-HC, PotPlayer, IINA). Install MPV/VLC or switch to Inbuilt Player in Settings.".to_string()
        );
    };

    let parsed_stream_url = url::Url::parse(stream_url.trim())
        .map_err(|_| "Invalid playback stream URL".to_string())?;
    if !matches!(parsed_stream_url.scheme(), "http" | "https")
        || parsed_stream_url.host_str().is_none()
    {
        return Err("Unsupported stream URL scheme for external player".to_string());
    }
    let safe_url = parsed_stream_url.as_str();
    // Players that can't send HTTP headers (VLC, MPC-HC, PotPlayer, IINA) get the token as a query
    // parameter. Jellyfin 10.11+/12 only accepts `ApiKey` (the legacy `api_key` returns 401 when
    // legacy authorization is disabled), so use that spelling. mpv gets an auth header instead.
    let authed_url_for_legacy = match token.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t)
            if !parsed_stream_url
                .query_pairs()
                .any(|(k, _)| crate::backend::normalizer::is_token_query_key(&k)) =>
        {
            let mut u = parsed_stream_url.clone();
            u.query_pairs_mut().append_pair("ApiKey", t);
            u.to_string()
        }
        _ => safe_url.to_string(),
    };
    let legacy_url = authed_url_for_legacy.as_str();

    match player.id.as_str() {
        "mpv" => spawn_mpv_at(
            &player.path,
            safe_url,
            title,
            start_seconds,
            Some(&settings.hwdec),
            token,
            audio_id,
            subtitle_id,
            audio_lang,
            subtitle_lang,
            Some(&settings.cache_size),
            Some(settings.audio_passthrough),
            external_subtitles,
        ),
        "vlc" => {
            let mut cmd = Command::new(&player.path);
            cmd.arg(format!("--meta-title=CrustyFin - {}", title));
            if let Some(sec) = start_seconds
                && sec > 0 {
                    cmd.arg(format!("--start-time={}", sec));
                }
            cmd.arg("--");
            cmd.arg(legacy_url);
            let child = cmd
                .spawn()
                .map_err(|e| format!("Failed launching VLC: {:#}", e))?;
            Ok(ExternalPlayerLaunch {
                player_id: "vlc".to_string(),
                message: format!("VLC launched via {}", player.path),
                child: Some(child),
                ipc_path: None,
                start_seconds: base_start,
            })
        }
        "mpc-hc" => {
            let mut cmd = Command::new(&player.path);
            cmd.arg(legacy_url);
            if let Some(sec) = start_seconds
                && sec > 0 {
                    cmd.arg("/start");
                    cmd.arg((sec * 1000).to_string());
                }
            let child = cmd
                .spawn()
                .map_err(|e| format!("Failed launching MPC-HC: {:#}", e))?;
            Ok(ExternalPlayerLaunch {
                player_id: "mpc-hc".to_string(),
                message: format!("MPC-HC launched via {}", player.path),
                child: Some(child),
                ipc_path: None,
                start_seconds: base_start,
            })
        }
        "potplayer" => {
            let mut cmd = Command::new(&player.path);
            cmd.arg(legacy_url);
            let child = cmd
                .spawn()
                .map_err(|e| format!("Failed launching PotPlayer: {:#}", e))?;
            Ok(ExternalPlayerLaunch {
                player_id: "potplayer".to_string(),
                message: format!("PotPlayer launched via {}", player.path),
                child: Some(child),
                ipc_path: None,
                start_seconds: base_start,
            })
        }
        "iina" => {
            if player.path.ends_with(".app") {
                Command::new("open")
                    .args(["-a", &player.path, legacy_url])
                    .spawn()
                    .map_err(|e| format!("Failed launching IINA: {:#}", e))?;
                Ok(ExternalPlayerLaunch {
                    player_id: "iina".to_string(),
                    message: format!("IINA launched via {}", player.path),
                    child: None,
                    ipc_path: None,
                    start_seconds: base_start,
                })
            } else {
                let mut cmd = Command::new(&player.path);
                cmd.arg("--no-stdin");
                if let Some(sec) = start_seconds
                    && sec > 0 {
                        cmd.arg(format!("--mpv-start={}", sec));
                    }
                cmd.arg("--");
                cmd.arg(legacy_url);
                let child = cmd
                    .spawn()
                    .map_err(|e| format!("Failed launching IINA CLI: {:#}", e))?;
                Ok(ExternalPlayerLaunch {
                    player_id: "iina".to_string(),
                    message: format!("IINA launched via {}", player.path),
                    child: Some(child),
                    ipc_path: None,
                    start_seconds: base_start,
                })
            }
        }
        "quicktime" => {
            Command::new("open")
                .args(["-a", "QuickTime Player", legacy_url])
                .spawn()
                .map_err(|e| format!("Failed launching QuickTime Player: {:#}", e))?;
            Ok(ExternalPlayerLaunch {
                player_id: "quicktime".to_string(),
                message: "QuickTime Player launched".to_string(),
                child: None,
                ipc_path: None,
                start_seconds: base_start,
            })
        }
        _ => {
            let child = Command::new(&player.path)
                .arg(legacy_url)
                .spawn()
                .map_err(|e| format!("Failed launching {}: {:#}", player.name, e))?;
            Ok(ExternalPlayerLaunch {
                player_id: player.id,
                message: format!("{} launched", player.name),
                child: Some(child),
                ipc_path: None,
                start_seconds: base_start,
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_mpv_at(
    mpv_path: &str,
    stream_url: &str,
    title: &str,
    start_seconds: Option<u64>,
    hwdec: Option<&str>,
    token: Option<&str>,
    audio_id: Option<&str>,
    subtitle_id: Option<&str>,
    audio_lang: Option<&str>,
    subtitle_lang: Option<&str>,
    cache_size: Option<&str>,
    passthrough: Option<bool>,
    external_subtitles: &[crate::backend::inbuilt_player::ExternalSubtitle],
) -> std::result::Result<ExternalPlayerLaunch, String> {
    static NEXT_IPC_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

    let parsed_url = url::Url::parse(stream_url.trim())
        .map_err(|_| "Invalid playback stream URL".to_string())?;
    if !matches!(parsed_url.scheme(), "http" | "https") || parsed_url.host_str().is_none() {
        return Err("Unsupported stream URL scheme for mpv".to_string());
    }
    let header_field = token.and_then(crate::backend::inbuilt_player::build_mpv_http_header_fields);
    let safe_stream_url = if header_field.is_some() {
        crate::backend::normalizer::strip_url_api_key(parsed_url.as_str())
    } else {
        parsed_url.to_string()
    };

    let pid = std::process::id();
    let seq = NEXT_IPC_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    #[cfg(target_os = "windows")]
    let ipc_path = format!(r"\\.\pipe\crustyfin-mpv-{}-{}", pid, seq);
    #[cfg(not(target_os = "windows"))]
    let ipc_path = std::env::temp_dir()
        .join(format!("crustyfin-mpv-{}-{}.sock", pid, seq))
        .to_string_lossy()
        .into_owned();

    let mut cmd = Command::new(mpv_path);
    cmd.arg(format!("--title=CrustyFin - {}", title));
    cmd.arg("--force-window=immediate");
    let hwdec_caps = crate::backend::models::HwdecCapabilities::detect();
    let resolved_hwdec = match hwdec {
        Some(raw) => hwdec_caps.resolve_hwdec(raw),
        None => hwdec_caps.default_hwdec(),
    };
    cmd.arg(format!("--hwdec={}", resolved_hwdec));
    cmd.arg(format!("--input-ipc-server={}", ipc_path));
    // Only Jellyfin streams are ever passed in; never let the ytdl hook spawn yt-dlp from PATH.
    cmd.arg("--ytdl=no");
    cmd.arg("--cache=yes");

    let cache_mb = cache_size.unwrap_or("512");
    cmd.arg(format!("--demuxer-max-bytes={}M", cache_mb));
    cmd.arg("--demuxer-readahead-secs=60");

    if passthrough.unwrap_or(false) {
        cmd.arg("--audio-spdif=ac3,dts,eac3,truehd,dtshd");
    }

    if let Some(sec) = start_seconds
        && sec > 0 {
            cmd.arg(format!("--start={}", sec));
        }

    if let Some(aid) = audio_id
        && !aid.trim().is_empty() {
            cmd.arg(format!("--aid={}", aid.trim()));
        }

    // Subtitle files stored next to the video come from the server separately; mpv numbers them
    // after the stream's own subtitle tracks, which is the id the request computed.
    let mut subtitle_id = subtitle_id.map(str::to_string);
    for sub in external_subtitles {
        let Ok(u) = url::Url::parse(&sub.url) else { continue };
        if !matches!(u.scheme(), "http" | "https") {
            continue;
        }
        cmd.arg(format!("--sub-files-append={}", u));
        if sub.select {
            subtitle_id = Some(sub.mpv_track_id.to_string());
        }
    }

    if let Some(sid) = subtitle_id.as_deref()
        && !sid.trim().is_empty() {
            cmd.arg(format!("--sid={}", sid.trim()));
        }

    if let Some(alang) = audio_lang
        && !alang.trim().is_empty() {
            cmd.arg(format!("--alang={}", alang.trim()));
        }

    if let Some(slang) = subtitle_lang
        && !slang.trim().is_empty() {
            cmd.arg(format!("--slang={}", slang.trim()));
        }

    if let Some(hdr) = header_field {
        cmd.arg(format!("--http-header-fields={}", hdr));
    }

    cmd.arg("--");
    cmd.arg(&safe_stream_url);

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn MPV: {:#}", e))?;

    Ok(ExternalPlayerLaunch {
        player_id: "mpv".to_string(),
        message: format!("MPV spawned successfully using {}", mpv_path),
        child: Some(child),
        ipc_path: Some(ipc_path),
        start_seconds: start_seconds.unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_pe(characteristics: u16) -> Vec<u8> {
        let mut img = vec![0u8; 512];
        img[..2].copy_from_slice(b"MZ");
        img[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        img[0x80..0x84].copy_from_slice(b"PE\0\0");
        img[0x80 + 22..0x80 + 24].copy_from_slice(&characteristics.to_le_bytes());
        img
    }

    #[test]
    fn pe_dll_check_accepts_only_dll_images() {
        assert!(is_pe_dll_image(&fake_pe(0x2022)));
        assert!(!is_pe_dll_image(&fake_pe(0x0022)), "an exe is not a DLL");
        assert!(!is_pe_dll_image(b"<html>404</html>"));
        assert!(!is_pe_dll_image(&[]));
        let mut bad_offset = fake_pe(0x2022);
        bad_offset[0x3C..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(!is_pe_dll_image(&bad_offset), "e_lfanew past the buffer must not panic");
        let mut truncated = fake_pe(0x2022);
        truncated.truncate(0x90);
        assert!(!is_pe_dll_image(&truncated));
    }

    #[test]
    fn replace_file_atomically_swaps_in_staged_file() {
        let dir = std::env::temp_dir().join(format!("crustyfin-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("libmpv-2.dll");
        let staged = dir.join("libmpv-2.dll.part");
        std::fs::write(&dest, b"old").unwrap();
        std::fs::write(&staged, b"new").unwrap();
        replace_file_atomically(&staged, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        assert!(!staged.exists());
        // Fresh install (no previous file) works too.
        std::fs::remove_file(&dest).unwrap();
        std::fs::write(&staged, b"first").unwrap();
        replace_file_atomically(&staged, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"first");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mpv_downloads_refuse_untrusted_hosts() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for url in [
            "http://github.com/mpv-player/mpv/releases/download/v1/mpv.zip",
            "https://evil.example/mpv.zip",
            "https://user:pw@github.com/mpv.zip",
        ] {
            let release = MpvReleaseInfo {
                tag_name: "v1".into(),
                asset_name: "mpv.zip".into(),
                download_url: url.into(),
                size_bytes: Some(10),
            };
            let err = rt
                .block_on(download_release_archive(&release, "MPV archive"))
                .expect_err(url);
            assert!(!format!("{err:#}").contains("HTTP"), "{url} must be refused before any request: {err:#}");
        }
    }

    #[test]
    fn parses_mpv_version_output() {
        assert_eq!(
            parse_mpv_version_line("mpv v0.42.0 Copyright © 2000-2026\nbuilt on Nov 5 2026"),
            Some("v0.42.0".to_string())
        );
        assert_eq!(
            parse_mpv_version_line("mpv 0.39.0-dirty Copyright"),
            Some("v0.39.0-dirty".to_string())
        );
    }

    #[test]
    fn picks_official_mpv_asset_for_target() {
        let assets = vec![
            GhReleaseAsset {
                name: "mpv-v0.42.0-x86_64-pc-windows-msvc-pdb.zip".into(),
                browser_download_url: "https://example.com/pdb.zip".into(),
                size: None,
            },
            GhReleaseAsset {
                name: "mpv-v0.42.0-x86_64-pc-windows-msvc.zip".into(),
                browser_download_url: "https://example.com/win.zip".into(),
                size: Some(28_696_222),
            },
            GhReleaseAsset {
                name: "mpv-v0.42.0-macos-15-arm.zip".into(),
                browser_download_url: "https://example.com/mac-arm.zip".into(),
                size: Some(48_835_385),
            },
            GhReleaseAsset {
                name: "mpv-v0.42.0-macos-15-intel.zip".into(),
                browser_download_url: "https://example.com/mac-intel.zip".into(),
                size: Some(53_343_668),
            },
        ];
        let picked = pick_mpv_release_asset(&assets);
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        assert!(picked.is_some());
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        assert!(picked.is_none());
    }

    #[test]
    fn parses_mpv_ipc_json_replies_skipping_events() {
        let stream = concat!(
            r#"{"event":"file-loaded"}"#,
            "\n",
            r#"{"data":1842.75,"request_id":1,"error":"success"}"#,
            "\n",
            r#"{"data":true,"request_id":2,"error":"success"}"#,
            "\n",
            r#"{"data":5400.0,"request_id":3,"error":"success"}"#,
            "\n",
            r#"{"data":false,"request_id":4,"error":"success"}"#,
            "\n",
        );
        let mut out_written = Vec::new();
        let state = query_mpv_ipc_over_rw(&mut out_written, stream.as_bytes()).unwrap();
        assert_eq!(out_written, MPV_IPC_BATCH);
        assert_eq!(state.position_secs, Some(1842.75));
        assert_eq!(state.paused, Some(true));
        assert_eq!(state.duration_secs, Some(5400.0));
        assert!(!state.eof_reached);
    }

    #[test]
    fn handles_unavailable_mpv_ipc_properties_cleanly() {
        let stream = concat!(
            r#"{"request_id":1,"error":"property unavailable"}"#,
            "\n",
            r#"{"data":false,"request_id":2,"error":"success"}"#,
            "\n",
            r#"{"request_id":3,"error":"property unavailable"}"#,
            "\n",
            r#"{"data":true,"request_id":4,"error":"success"}"#,
            "\n",
        );
        let mut out_written = Vec::new();
        let state = query_mpv_ipc_over_rw(&mut out_written, stream.as_bytes()).unwrap();
        assert_eq!(state.position_secs, None);
        assert_eq!(state.paused, Some(false));
        assert_eq!(state.duration_secs, None);
        assert!(state.eof_reached);
    }

    #[test]
    fn queries_live_mpv_ipc_pipe_if_installed() {
        let Some(mpv_path) = find_mpv_binary() else {
            return;
        };
        #[cfg(target_os = "windows")]
        let ipc_path = format!(r"\\.\pipe\crustyfin-test-ipc-{}", std::process::id());
        #[cfg(not(target_os = "windows"))]
        let ipc_path = std::env::temp_dir()
            .join(format!("crustyfin-test-ipc-{}.sock", std::process::id()))
            .to_string_lossy()
            .into_owned();

        let mut cmd = Command::new(&mpv_path);
        cmd.args([
            "--no-config",
            "--idle=yes",
            "--vo=null",
            "--ao=null",
            "--really-quiet",
            &format!("--input-ipc-server={}", ipc_path),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }

        let child = cmd.spawn().expect("spawn live mpv for IPC test");
        struct KillOnDrop(
            std::process::Child,
            #[cfg_attr(target_os = "windows", allow(dead_code))] String,
        );
        impl Drop for KillOnDrop {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
                #[cfg(not(target_os = "windows"))]
                let _ = std::fs::remove_file(&self.1);
            }
        }
        let _guard = KillOnDrop(child, ipc_path.clone());

        let mut first = None;
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if let Ok(state) = query_mpv_ipc_state(&ipc_path) {
                first = Some(state);
                break;
            }
        }
        let s1 = first.expect("first query_mpv_ipc_state call should succeed against live mpv");
        assert_eq!(s1.paused, Some(false));
        let s2 = query_mpv_ipc_state(&ipc_path)
            .expect("second sequential query_mpv_ipc_state call should reuse pipe cleanly");
        assert_eq!(s2.paused, Some(false));
    }
}
