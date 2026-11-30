//! Native in-app updater backend:
//! - Checks GitHub Releases API or custom `latest.json` over HTTPS (honors OS proxy & certs).
//! - Streams platform installers with live progress events and cancellation support.
//! - Computes & enforces SHA-256 integrity checks before permitting launch.
//! - Automatically saves a full self-contained backup (`10remotehub.backup.v1`, including photos
//!   and initial raw key packets) before any upgrade begins.
//! - Launches the verified official installer (`.pkg` on macOS, UAC-aware `Setup.exe` on Windows)
//!   and cleanly shuts down runtime collectors so upgrade overwrite never hits locked files.

use remotehub_core::updater::{
    BUNDLED_UPDATE_PUBLIC_KEY_PEM, DEFAULT_UPDATE_FEED_URL, MAX_INSTALLER_BYTES,
    MAX_MANIFEST_BYTES, ReleaseInfo, UpdatePreferences, current_platform_target, is_newer_version,
    parse_release_manifest, parse_sha256sums_for_asset, sanitize_asset_filename,
    validate_update_url, verify_rsa_sha256_signature,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MAX_CHECKSUMS_BYTES: usize = 512 * 1024;
const MAX_SIGNATURE_BYTES: usize = 64 * 1024;

/// Stream an HTTP response body while enforcing a hard byte cap BEFORE buffering in memory (R5-24).
async fn read_response_bytes_limited(
    mut resp: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, String> {
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            return Err(format!("{label}体积超出安全限制"));
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取{label}失败：{e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("{label}体积超出安全限制"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSettingsSnapshot {
    pub current_version: String,
    pub platform_target: String,
    pub auto_check: bool,
    pub feed_url: String,
    pub default_feed_url: String,
    pub skipped_version: String,
    pub backups_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub platform_target: String,
    pub available: bool,
    pub skipped: bool,
    pub feed_url: String,
    pub release: Option<ReleaseInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgressEvent {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadedUpdate {
    pub version: String,
    pub asset_name: String,
    pub file_path: String,
    pub sha256: String,
    pub sha256_verified: bool,
    pub signature_verified: bool,
    pub size_bytes: u64,
    pub backup_path: Option<String>,
}

fn build_http_client(current_version: &str, timeout_secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("10RemoteHub/{current_version}"))
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))
}

fn hex_digest(digest: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for &b in digest {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

pub fn sha256_of_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("无法打开安装包进行校验：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = std::io::Read::read(&mut file, &mut buf)
            .map_err(|e| format!("读取安装包失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_digest(&hasher.finalize()))
}

fn build_detached_sig_url(base_url: &str) -> String {
    if let Some((path, rest)) = base_url.split_once('?') {
        format!("{path}.sig?{rest}")
    } else if let Some((path, rest)) = base_url.split_once('#') {
        format!("{path}.sig#{rest}")
    } else {
        format!("{base_url}.sig")
    }
}

pub async fn fetch_update_check(
    current_version: &str,
    prefs: &UpdatePreferences,
    override_feed_url: Option<&str>,
    allow_loopback_http: bool,
) -> Result<UpdateCheckResult, String> {
    fetch_update_check_with_key(
        current_version,
        prefs,
        override_feed_url,
        allow_loopback_http,
        BUNDLED_UPDATE_PUBLIC_KEY_PEM,
    )
    .await
}

pub async fn fetch_update_check_with_key(
    current_version: &str,
    prefs: &UpdatePreferences,
    override_feed_url: Option<&str>,
    allow_loopback_http: bool,
    public_key_pem: &str,
) -> Result<UpdateCheckResult, String> {
    let raw_feed = override_feed_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| prefs.effective_feed_url());
    let feed_url = validate_update_url(raw_feed, allow_loopback_http).map_err(|e| e.to_string())?;
    let platform_target = current_platform_target().to_string();

    let client = build_http_client(current_version, 20)?;
    let resp = client
        .get(&feed_url)
        .header("Accept", "application/vnd.github+json, application/json")
        .send()
        .await
        .map_err(|e| format!("无法连接更新源，请检查网络或配置镜像地址：{e}"))?;

    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        if code == 404 {
            return Err("更新源暂未发布正式版本（HTTP 404）".to_string());
        }
        if code == 403 || code == 429 {
            return Err("更新接口请求受限，请稍后再试或在设置中改用加速镜像".to_string());
        }
        return Err(format!("检查更新失败（HTTP {code}）"));
    }

    let bytes = read_response_bytes_limited(resp, MAX_MANIFEST_BYTES, "更新清单").await?;
    let body = String::from_utf8(bytes.clone())
        .map_err(|_| "更新清单不是有效的 UTF-8 JSON".to_string())?;

    let mut release = parse_release_manifest(&body, &platform_target, allow_loopback_http)
        .map_err(|e| e.to_string())?;

    // Verify cryptographic publisher identity (RSA-PKCS#1 v1.5 SHA-256):
    // - GitHub Releases: clear any unsigned inline notes hash, verify `SHA256SUMS.sig` over exact
    //   `SHA256SUMS` bytes, and ONLY accept the asset hash when it appears inside that signed file!
    // - Custom `latest.json`: verify `{feed_url}.sig` over exact `latest.json` bytes (parity with V0.3.2).
    if let Some(sums_url) = release.checksums_url.clone() {
        // Never allow an unsigned release-notes hash to be treated as publisher-verified.
        release.expected_sha256 = None;
        release.signature_verified = false;
        if let Ok(sums_resp) = client.get(&sums_url).send().await {
            if sums_resp.status().is_success() {
                if let Ok(sums_bytes) =
                    read_response_bytes_limited(sums_resp, MAX_CHECKSUMS_BYTES, "校验清单").await
                {
                    let signed_hash = std::str::from_utf8(&sums_bytes)
                        .ok()
                        .and_then(|t| parse_sha256sums_for_asset(t, &release.asset_name));
                    if let Some(sig_url) = release.signature_url.clone() {
                        if let Ok(sig_resp) = client.get(&sig_url).send().await {
                            if sig_resp.status().is_success() {
                                let sig_bytes = read_response_bytes_limited(
                                    sig_resp,
                                    MAX_SIGNATURE_BYTES,
                                    "校验清单签名",
                                )
                                .await?;
                                verify_rsa_sha256_signature(
                                    &sums_bytes,
                                    &sig_bytes,
                                    public_key_pem,
                                )
                                .map_err(|e| e.to_string())?;
                                if let Some(hash) = signed_hash {
                                    release.expected_sha256 = Some(hash);
                                    release.signature_verified = true;
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        let sig_url = build_detached_sig_url(&feed_url);
        if let Ok(sig_resp) = client.get(&sig_url).send().await {
            if sig_resp.status().is_success() {
                let sig_bytes = read_response_bytes_limited(
                    sig_resp,
                    MAX_SIGNATURE_BYTES,
                    "更新清单签名",
                )
                .await?;
                verify_rsa_sha256_signature(&bytes, &sig_bytes, public_key_pem)
                    .map_err(|e| e.to_string())?;
                release.signature_verified = true;
            }
        }
    }

    let available =
        is_newer_version(current_version, &release.version).map_err(|e| e.to_string())?;
    let skipped = available
        && !prefs.skipped_version.is_empty()
        && prefs
            .skipped_version
            .trim_start_matches(['v', 'V'])
            .eq_ignore_ascii_case(&release.version);

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        platform_target,
        available,
        skipped,
        feed_url,
        release: Some(release),
    })
}

async fn wait_cancelled(cancel_flag: &AtomicBool) {
    while !cancel_flag.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub async fn stream_download_and_verify<F>(
    current_version: &str,
    updates_dir: &Path,
    release: &ReleaseInfo,
    backup_path: Option<String>,
    cancel_flag: Arc<AtomicBool>,
    allow_loopback_http: bool,
    mut on_progress: F,
) -> Result<DownloadedUpdate, String>
where
    F: FnMut(UpdateProgressEvent),
{
    if !release.signature_verified {
        return Err(
            "发布源缺少或未通过官方发布者数字签名验证，出于安全原因已拒绝自动下载与安装；请前往官方发布页核对后手动下载。"
                .to_string(),
        );
    }
    let expected_sha = release
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| {
            "发布源未提供官方 SHA-256 校验指纹，出于安全原因已拒绝自动安装；请前往官方发布页核对后手动下载。"
                .to_string()
        })?;

    let url = validate_update_url(&release.download_url, allow_loopback_http)
        .map_err(|e| e.to_string())?;
    let safe_name = sanitize_asset_filename(&release.asset_name).map_err(|e| e.to_string())?;

    fs::create_dir_all(updates_dir).map_err(|e| format!("无法创建更新缓存目录：{e}"))?;
    let final_path = updates_dir.join(&safe_name);
    let part_path = updates_dir.join(format!("{safe_name}.part"));
    let _ = fs::remove_file(&part_path);

    let client = build_http_client(current_version, 600)?;
    let mut resp = tokio::select! {
        biased;
        () = wait_cancelled(&cancel_flag) => {
            on_progress(UpdateProgressEvent {
                stage: "cancelled".to_string(),
                downloaded_bytes: 0,
                total_bytes: release.size_bytes,
                percent: 0,
                message: "已取消下载".to_string(),
            });
            return Err("已取消下载".to_string());
        }
        res = client.get(&url).send() => {
            res.map_err(|e| format!("下载安装包失败：{e}"))?
        }
    };

    if !resp.status().is_success() {
        return Err(format!("安装包下载失败（HTTP {}）", resp.status().as_u16()));
    }

    let total_bytes = resp.content_length().or(release.size_bytes);
    if let Some(total) = total_bytes {
        if total > MAX_INSTALLER_BYTES {
            return Err("安装包体积超出安全限制（250 MB），已中止下载".to_string());
        }
    }

    let mut out_file =
        File::create(&part_path).map_err(|e| format!("无法创建临时安装包文件：{e}"))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    on_progress(UpdateProgressEvent {
        stage: "downloading".to_string(),
        downloaded_bytes: 0,
        total_bytes,
        percent: 0,
        message: format!("正在下载 {safe_name}…"),
    });

    loop {
        let next_chunk = tokio::select! {
            biased;
            () = wait_cancelled(&cancel_flag) => {
                drop(out_file);
                let _ = fs::remove_file(&part_path);
                on_progress(UpdateProgressEvent {
                    stage: "cancelled".to_string(),
                    downloaded_bytes: downloaded,
                    total_bytes,
                    percent: 0,
                    message: "已取消下载".to_string(),
                });
                return Err("已取消下载".to_string());
            }
            c = resp.chunk() => {
                c.map_err(|e| {
                    let _ = fs::remove_file(&part_path);
                    format!("下载中断：{e}")
                })?
            }
        };
        let Some(chunk) = next_chunk else {
            break;
        };

        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > MAX_INSTALLER_BYTES {
            drop(out_file);
            let _ = fs::remove_file(&part_path);
            return Err("安装包体积超出安全限制（250 MB），已中止下载".to_string());
        }

        out_file.write_all(&chunk).map_err(|e| {
            let _ = fs::remove_file(&part_path);
            format!("写入临时文件失败：{e}")
        })?;
        hasher.update(&chunk);

        if last_emit.elapsed() >= Duration::from_millis(120) {
            last_emit = Instant::now();
            let percent = total_bytes
                .filter(|&t| t > 0)
                .map(|t| ((downloaded.saturating_mul(100)) / t).min(99) as u8)
                .unwrap_or(0);
            on_progress(UpdateProgressEvent {
                stage: "downloading".to_string(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent,
                message: format!("正在下载 {safe_name}…"),
            });
        }
    }

    out_file.flush().map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("保存安装包失败：{e}")
    })?;
    drop(out_file);

    on_progress(UpdateProgressEvent {
        stage: "verifying".to_string(),
        downloaded_bytes: downloaded,
        total_bytes: Some(downloaded),
        percent: 100,
        message: "正在校验安装包完整性…".to_string(),
    });

    let actual_sha256 = hex_digest(&hasher.finalize());
    if !actual_sha256.eq_ignore_ascii_case(expected_sha) {
        let _ = fs::remove_file(&part_path);
        on_progress(UpdateProgressEvent {
            stage: "error".to_string(),
            downloaded_bytes: downloaded,
            total_bytes: Some(downloaded),
            percent: 0,
            message: "安装包完整性校验未通过，已自动删除损坏文件".to_string(),
        });
        return Err("安装包完整性校验未通过（SHA-256 不匹配），已自动删除文件，请重试".to_string());
    }
    let sha256_verified = true;

    if cancel_flag.load(Ordering::SeqCst) {
        let _ = fs::remove_file(&part_path);
        on_progress(UpdateProgressEvent {
            stage: "cancelled".to_string(),
            downloaded_bytes: downloaded,
            total_bytes: Some(downloaded),
            percent: 0,
            message: "已取消下载".to_string(),
        });
        return Err("已取消下载".to_string());
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("保存校验后的安装包失败：{e}")
    })?;

    on_progress(UpdateProgressEvent {
        stage: "ready".to_string(),
        downloaded_bytes: downloaded,
        total_bytes: Some(downloaded),
        percent: 100,
        message: if sha256_verified {
            "安装包下载并校验完成，点击立即安装即可升级".to_string()
        } else {
            "安装包已下载完成，核对指纹后即可启动安装".to_string()
        },
    });

    Ok(DownloadedUpdate {
        version: release.version.clone(),
        asset_name: safe_name,
        file_path: final_path.display().to_string(),
        sha256: actual_sha256,
        sha256_verified,
        signature_verified: release.signature_verified,
        size_bytes: downloaded,
        backup_path,
    })
}

/// Launches the verified native installer using the platform's standard shell handoff
/// (macOS Installer.app for `.pkg`, Windows UAC-aware ShellExecuteW for `Setup.exe`).
pub fn launch_installer(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err("找不到已下载的安装包，请重新下载".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("无法启动安装程序：{e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        launch_windows_shell_open(path.as_os_str())
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("无法打开安装包：{e}"))?;
        Ok(())
    }
}

pub fn open_folder_or_url(target: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("无法打开：{e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        launch_windows_shell_open(std::ffi::OsStr::new(target))
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("无法打开：{e}"))?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn launch_windows_shell_open(target: &std::ffi::OsStr) -> Result<(), String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let file: Vec<u16> = target.encode_wide().chain(Some(0)).collect();
    let rc = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            1, // SW_SHOWNORMAL
        )
    };
    if rc <= 32 {
        return Err(format!("无法启动安装程序（系统返回码 {rc}）"));
    }
    Ok(())
}

pub fn default_update_feed_url() -> String {
    DEFAULT_UPDATE_FEED_URL.to_string()
}

pub fn make_settings_snapshot(
    current_version: &str,
    prefs: &UpdatePreferences,
    config_dir: &Path,
) -> UpdateSettingsSnapshot {
    let backups_dir: PathBuf = config_dir.join("backups");
    UpdateSettingsSnapshot {
        current_version: current_version.to_string(),
        platform_target: current_platform_target().to_string(),
        auto_check: prefs.auto_check,
        feed_url: prefs.feed_url.clone(),
        default_feed_url: default_update_feed_url(),
        skipped_version: prefs.skipped_version.clone(),
        backups_dir: backups_dir.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use remotehub_core::updater::sha256_hex_bytes;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    // Throwaway RSA-2048 test-only keypair (NEVER used for production releases).
    const TEST_PUB_PEM: &str = "\
-----BEGIN PUBLIC KEY-----
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAxkH/L8jytvRkW1Ln5mij
jkkxa1IjsashE9OMn56SGZxWSps8mb9NlhhlHZ4Cd08/LZg1ktct+eDkzc8GIjp1
viXCKQRprNkjArwh/bKxqeQntaYcyyhmmdNoWQ6gUfWY2XOqcoNnSpql83TTHQCg
M3/yE8/9+3IQLwlLbPtuTyjuaeszEkMA3rlqfsx2V5kntB6q7KxiH9RcuX/YhChI
YLt/nd6y+W+bMjrF5u2E009N8Hf70qO9lhJlkunWVejXu2JDb+ObV9XQfYzfUMZn
ZQXb/UB1JLtdJaAdApyEPqinIECFvGpXMoboxgUw9m1XMzGlvbmNvOHuLXLzdjVc
cQIDAQAB
-----END PUBLIC KEY-----";
    const TEST_P_HEX: &str = "fe2bd4543bff8bc25d307bc26fcc96d7989c9ca048f0dc1f6e5d0ceb0108e8ee4b1849d4c77a1129ad1725d199b79d6210af924f122deea4c8aeae814d32162ad069204eb88f395e11127e68fb3fab19ce96a669d6d65f491fd8eadc1f65b0b1cdd6226964f87933d4d5eef6e70dbf333a695833cc44e2cd49291d11034ad4df";
    const TEST_Q_HEX: &str = "c7af2d7f5d539603fc7b08fb88dc591f5eade75d4e36e2115b86233d49ee5957d185305ad1f5b962e39372083e031e139529f8b5dfb1919e7ce70c65a159bc742a0fef070dad10f2e19cac25cdf39528a6f20a1523a6d01c06b3f9d05f05bb1f00f73fed15c853404da2dd4205e745cdd857400af958f12395af114c419528af";
    const TEST_DP_HEX: &str = "9912725c8c89b974c3c4c833f03ac9796c3a9d855688603939b1266f7d7f0d313dde91d0689616320041599062c017339112fbcd4d0886998d16ce97a6930c909a554594c347d667d5664ae514b3626b3764b93232a5865b36a7dfc1d3d2dd5827bbd79b9ba89ceddf373c244c40962ed6f5cc9ddd5e7b2ce0ebb6caa12df707";
    const TEST_DQ_HEX: &str = "3fba94d6b53e5bfe61b212a7d4821e9f78642017134348db294ea2288953dc87be82b77004da5b9447f562cb669f301627e101536a550d987b5c72046d7e6a3ad8c1c5138735d8d6eb52494eb7702a06936163fe632675fcbbd6ecbfa7d3f86868b2806076373cfaa4cc79b8fc915721df0dd98ea70dcfc7ff99a3f7a666a859";
    const TEST_QINV_HEX: &str = "76f7d42c1f9e9bd4025b2c5fdcc4cf021b844742925080efbf26072d51f0bb13623d0a935378f74c1c26b8c0b1137c46c5c5c05c07a7b1af9edb62d11605ca4398789adda9ee188b173ffc76c3aff94052dbf3d92a86552a0e9a656843e30d35737dbeee3bfe901acd1182dd2f4afa9d36f2b01e8f374da96aae859b8f3ce6b4";

    #[derive(Clone, PartialEq, Eq)]
    struct TestBig(Vec<u32>);

    impl TestBig {
        fn trim(&mut self) {
            while self.0.last() == Some(&0) {
                self.0.pop();
            }
        }
        fn from_hex(hex: &str) -> Self {
            let mut bytes = Vec::with_capacity(hex.len().div_ceil(2));
            let s = if hex.len() % 2 == 1 {
                format!("0{hex}")
            } else {
                hex.to_string()
            };
            for i in (0..s.len()).step_by(2) {
                bytes.push(u8::from_str_radix(&s[i..i + 2], 16).unwrap());
            }
            Self::from_be(&bytes)
        }
        fn from_be(bytes: &[u8]) -> Self {
            let mut limbs = Vec::new();
            let mut i = bytes.len();
            while i > 0 {
                let start = i.saturating_sub(4);
                let mut v = 0u32;
                for &b in &bytes[start..i] {
                    v = (v << 8) | u32::from(b);
                }
                limbs.push(v);
                i = start;
            }
            let mut out = Self(limbs);
            out.trim();
            out
        }
        fn to_be_padded(&self, len: usize) -> Vec<u8> {
            let mut out = vec![0u8; len];
            for (idx, &limb) in self.0.iter().enumerate() {
                let be = limb.to_be_bytes();
                for (j, &byte) in be.iter().enumerate() {
                    let pos = idx * 4 + (3 - j);
                    if pos < len {
                        out[len - 1 - pos] = byte;
                    }
                }
            }
            out
        }
        fn cmp_mag(&self, rhs: &Self) -> std::cmp::Ordering {
            self.0.len().cmp(&rhs.0.len()).then_with(|| {
                for (a, b) in self.0.iter().rev().zip(rhs.0.iter().rev()) {
                    let c = a.cmp(b);
                    if c != std::cmp::Ordering::Equal {
                        return c;
                    }
                }
                std::cmp::Ordering::Equal
            })
        }
        fn bit_len(&self) -> usize {
            match self.0.last() {
                None => 0,
                Some(&t) => (self.0.len() - 1) * 32 + (32 - t.leading_zeros() as usize),
            }
        }
        fn get_bit(&self, bit: usize) -> bool {
            let l = bit / 32;
            l < self.0.len() && ((self.0[l] >> (bit % 32)) & 1) != 0
        }
        fn shl1_add(&mut self, bit: bool) {
            let mut c = u64::from(bit);
            for l in &mut self.0 {
                let v = (u64::from(*l) << 1) | c;
                *l = v as u32;
                c = v >> 32;
            }
            if c != 0 {
                self.0.push(c as u32);
            }
        }
        fn add(&self, rhs: &Self) -> Self {
            let n = self.0.len().max(rhs.0.len());
            let mut out = Vec::with_capacity(n + 1);
            let mut c = 0u64;
            for i in 0..n {
                let a = u64::from(*self.0.get(i).unwrap_or(&0));
                let b = u64::from(*rhs.0.get(i).unwrap_or(&0));
                let s = a + b + c;
                out.push(s as u32);
                c = s >> 32;
            }
            if c != 0 {
                out.push(c as u32);
            }
            Self(out)
        }
        fn sub(&self, rhs: &Self) -> Self {
            let mut out = self.0.clone();
            let mut borrow = 0i64;
            for (i, slot) in out.iter_mut().enumerate() {
                let a = i64::from(*slot);
                let b = i64::from(*rhs.0.get(i).unwrap_or(&0));
                let mut d = a - b - borrow;
                if d < 0 {
                    d += 1i64 << 32;
                    borrow = 1;
                } else {
                    borrow = 0;
                }
                *slot = d as u32;
            }
            let mut r = Self(out);
            r.trim();
            r
        }
        fn mul(&self, rhs: &Self) -> Self {
            if self.0.is_empty() || rhs.0.is_empty() {
                return Self(Vec::new());
            }
            let mut out = vec![0u32; self.0.len() + rhs.0.len()];
            for (i, &a) in self.0.iter().enumerate() {
                let mut c = 0u64;
                for (j, &b) in rhs.0.iter().enumerate() {
                    let p = u64::from(a) * u64::from(b) + u64::from(out[i + j]) + c;
                    out[i + j] = p as u32;
                    c = p >> 32;
                }
                out[i + rhs.0.len()] = c as u32;
            }
            let mut r = Self(out);
            r.trim();
            r
        }
        fn rem(&self, m: &Self) -> Self {
            if self.cmp_mag(m) == std::cmp::Ordering::Less {
                return self.clone();
            }
            let mut r = Self(Vec::new());
            for bit in (0..self.bit_len()).rev() {
                r.shl1_add(self.get_bit(bit));
                if r.cmp_mag(m) != std::cmp::Ordering::Less {
                    r = r.sub(m);
                }
            }
            r
        }
        fn modpow(&self, exp: &Self, m: &Self) -> Self {
            let mut res = Self(vec![1]);
            let mut base = self.rem(m);
            for bit in 0..exp.bit_len() {
                if exp.get_bit(bit) {
                    res = res.mul(&base).rem(m);
                }
                if bit + 1 < exp.bit_len() {
                    base = base.mul(&base).rem(m);
                }
            }
            res
        }
    }

    fn sign_for_test(message: &[u8]) -> Vec<u8> {
        const SHA256_DER_PREFIX: [u8; 19] = [
            0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x01, 0x05, 0x00, 0x04, 0x20,
        ];
        let digest = Sha256::digest(message);
        let k = 256usize;
        let t_len = SHA256_DER_PREFIX.len() + digest.len();
        let mut em = Vec::with_capacity(k);
        em.push(0x00);
        em.push(0x01);
        em.resize(k - t_len - 1, 0xFF);
        em.push(0x00);
        em.extend_from_slice(&SHA256_DER_PREFIX);
        em.extend_from_slice(&digest);

        let p = TestBig::from_hex(TEST_P_HEX);
        let q = TestBig::from_hex(TEST_Q_HEX);
        let dp = TestBig::from_hex(TEST_DP_HEX);
        let dq = TestBig::from_hex(TEST_DQ_HEX);
        let qinv = TestBig::from_hex(TEST_QINV_HEX);
        let m = TestBig::from_be(&em);
        let m1 = m.modpow(&dp, &p);
        let m2 = m.modpow(&dq, &q);
        let m2p = m2.rem(&p);
        let diff = if m1.cmp_mag(&m2p) != std::cmp::Ordering::Less {
            m1.sub(&m2p)
        } else {
            m1.add(&p).sub(&m2p)
        };
        let h = qinv.mul(&diff).rem(&p);
        let sig = m2.add(&h.mul(&q));
        sig.to_be_padded(k)
    }

    fn serve_once(responses: Vec<(String, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for _ in 0..responses.len() {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body = responses
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, b)| b.as_slice())
                    .unwrap_or(b"not found");
                let status = if responses.iter().any(|(p, _)| p == path) {
                    "200 OK"
                } else {
                    "404 Not Found"
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    #[test]
    fn end_to_end_signed_check_download_and_sha256_verify_against_local_server() {
        let payload = b"mock-10remotehub-installer-binary-content-v1.0.1".to_vec();
        let valid_sha = sha256_hex_bytes(&payload);
        let target = current_platform_target();
        let ext = if target.starts_with("macos") {
            "pkg"
        } else if target.starts_with("win") {
            "exe"
        } else {
            "deb"
        };
        let filename = format!("10RemoteHub-1.0.1-{target}-Setup.{ext}");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let manifest = format!(
            r#"{{
                "version": "1.0.1",
                "published_at": "2026-11-25T10:00:00Z",
                "notes": "- 修复稳定性\n- 新增应用内升级",
                "release_url": "{base}/releases/v1.0.1",
                "platforms": {{
                    "{target}": {{
                        "filename": "{filename}",
                        "url": "{base}/download/{filename}",
                        "sha256": "{valid_sha}",
                        "size": {}
                    }}
                }}
            }}"#,
            payload.len()
        );
        let dl_path = format!("/download/{filename}");
        let manifest_bytes = manifest.into_bytes();
        let sig_bytes = sign_for_test(&manifest_bytes);
        let payload_clone = payload.clone();
        thread::spawn(move || {
            for _ in 0..3 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let body: &[u8] = if path == "/latest.json" {
                    &manifest_bytes
                } else if path == "/latest.json.sig" {
                    &sig_bytes
                } else if path == dl_path {
                    &payload_clone
                } else {
                    b""
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });

        let rt = tauri::async_runtime::handle();
        let prefs = UpdatePreferences::default();
        let check = rt
            .block_on(fetch_update_check_with_key(
                "1.0.0",
                &prefs,
                Some(&format!("{base}/latest.json")),
                true,
                TEST_PUB_PEM,
            ))
            .unwrap();
        assert!(check.available);
        let rel = check.release.unwrap();
        assert!(rel.signature_verified);
        assert_eq!(rel.version, "1.0.1");
        assert_eq!(rel.expected_sha256.as_deref(), Some(valid_sha.as_str()));

        let tmp = std::env::temp_dir().join(format!("rh-upd-ok-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let mut stages = Vec::new();
        let downloaded = rt
            .block_on(stream_download_and_verify(
                "1.0.0",
                &tmp,
                &rel,
                Some("/tmp/mock-backup.json".to_string()),
                Arc::new(AtomicBool::new(false)),
                true,
                |ev| stages.push(ev.stage),
            ))
            .unwrap();
        assert!(downloaded.sha256_verified);
        assert!(downloaded.signature_verified);
        assert_eq!(downloaded.sha256, valid_sha);
        assert!(Path::new(&downloaded.file_path).is_file());
        assert!(stages.contains(&"downloading".to_string()));
        assert!(stages.contains(&"ready".to_string()));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn valid_sha256_with_missing_or_wrong_signature_is_rejected() {
        let payload = b"legit-looking-bytes-without-publisher-sig".to_vec();
        let valid_sha = sha256_hex_bytes(&payload);
        let target = current_platform_target();
        let ext = if target.starts_with("macos") {
            "pkg"
        } else if target.starts_with("win") {
            "exe"
        } else {
            "deb"
        };
        let filename = format!("10RemoteHub-1.0.9-{target}-Setup.{ext}");

        // 1. Missing `.sig` (404) -> signature_verified = false -> download refused even with valid SHA-256!
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let manifest = format!(
            r#"{{
                "version": "1.0.9",
                "published_at": "2026-11-25T10:00:00Z",
                "notes": "unsigned",
                "release_url": "{base}/releases/v1.0.9",
                "platforms": {{
                    "{target}": {{
                        "filename": "{filename}",
                        "url": "{base}/download/{filename}",
                        "sha256": "{valid_sha}",
                        "size": {}
                    }}
                }}
            }}"#,
            payload.len()
        );
        let manifest_bytes = manifest.clone().into_bytes();
        thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (status, body): (&str, &[u8]) = if path == "/latest.json" {
                    ("200 OK", &manifest_bytes)
                } else {
                    ("404 Not Found", b"missing sig")
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });
        let rt = tauri::async_runtime::handle();
        let prefs = UpdatePreferences::default();
        let unsigned_check = rt
            .block_on(fetch_update_check_with_key(
                "1.0.0",
                &prefs,
                Some(&format!("{base}/latest.json")),
                true,
                TEST_PUB_PEM,
            ))
            .unwrap();
        let unsigned_rel = unsigned_check.release.unwrap();
        assert!(!unsigned_rel.signature_verified);
        let tmp = std::env::temp_dir().join(format!("rh-upd-nosig-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let err = rt
            .block_on(stream_download_and_verify(
                "1.0.0",
                &tmp,
                &unsigned_rel,
                None,
                Arc::new(AtomicBool::new(false)),
                true,
                |_| {},
            ))
            .unwrap_err();
        assert!(err.contains("签名"));

        // 2. Wrong / tampered `.sig` -> rejected immediately at fetch_update_check_with_key!
        let mut wrong_sig = sign_for_test(manifest.as_bytes());
        wrong_sig[10] ^= 0xFF;
        let bad_base = serve_once(vec![
            ("/latest.json".to_string(), manifest.into_bytes()),
            ("/latest.json.sig".to_string(), wrong_sig),
        ]);
        let bad_res = rt.block_on(fetch_update_check_with_key(
            "1.0.0",
            &prefs,
            Some(&format!("{bad_base}/latest.json")),
            true,
            TEST_PUB_PEM,
        ));
        assert!(bad_res.is_err());
        assert!(bad_res.unwrap_err().contains("签名"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn tampered_installer_fails_sha256_and_deletes_temp_file() {
        let base = serve_once(vec![(
            "/installer.pkg".to_string(),
            b"tampered-corrupt-bytes".to_vec(),
        )]);
        let bad_release = ReleaseInfo {
            version: "1.0.2".to_string(),
            published_at: String::new(),
            notes: String::new(),
            release_url: format!("{base}/releases"),
            asset_name: "10RemoteHub-1.0.2-macos-arm64-Setup.pkg".to_string(),
            download_url: format!("{base}/installer.pkg"),
            expected_sha256: Some(
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            ),
            checksums_url: None,
            signature_url: None,
            signature_verified: true,
            size_bytes: Some(22),
        };
        let tmp = std::env::temp_dir().join(format!("rh-upd-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let res = tauri::async_runtime::handle().block_on(stream_download_and_verify(
            "1.0.0",
            &tmp,
            &bad_release,
            None,
            Arc::new(AtomicBool::new(false)),
            true,
            |_| {},
        ));
        assert!(res.is_err());
        assert!(!tmp.join(&bad_release.asset_name).exists());
        assert!(!tmp.join(format!("{}.part", bad_release.asset_name)).exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn missing_expected_sha256_is_rejected_before_download() {
        let no_hash_release = ReleaseInfo {
            version: "1.0.3".to_string(),
            published_at: String::new(),
            notes: String::new(),
            release_url: "https://github.com/yizhixiaoheigou/10RemoteHub/releases".to_string(),
            asset_name: "10RemoteHub-1.0.3-macos-arm64-Setup.pkg".to_string(),
            download_url: "https://example.invalid/installer.pkg".to_string(),
            expected_sha256: None,
            checksums_url: None,
            signature_url: None,
            signature_verified: true,
            size_bytes: Some(22),
        };
        let tmp = std::env::temp_dir().join(format!("rh-upd-nohash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let res = tauri::async_runtime::handle().block_on(stream_download_and_verify(
            "1.0.0",
            &tmp,
            &no_hash_release,
            None,
            Arc::new(AtomicBool::new(false)),
            true,
            |_| {},
        ));
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("SHA-256"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn github_release_requires_asset_entry_inside_signed_sha256sums() {
        let payload = b"mock-github-release-installer-v1.0.5".to_vec();
        let valid_sha = sha256_hex_bytes(&payload);
        let target = current_platform_target();
        let ext = if target.starts_with("macos") {
            "pkg"
        } else if target.starts_with("win") {
            "exe"
        } else {
            "deb"
        };
        let filename = format!("10RemoteHub-1.0.5-{target}-Setup.{ext}");

        // Case 1: Signed SHA256SUMS does NOT contain `filename`, even though unsigned `body` mentions valid_sha!
        // MUST leave signature_verified = false and expected_sha256 = None, and reject download!
        let listener1 = TcpListener::bind("127.0.0.1:0").unwrap();
        let base1 = format!("http://127.0.0.1:{}", listener1.local_addr().unwrap().port());
        let gh_body_1 = format!(
            r#"{{
                "tag_name": "v1.0.5",
                "published_at": "2026-11-25T10:00:00Z",
                "html_url": "{base1}/releases/v1.0.5",
                "body": "{valid_sha}  {filename}",
                "assets": [
                    {{ "name": "{filename}", "browser_download_url": "{base1}/dl/{filename}", "size": {} }},
                    {{ "name": "SHA256SUMS", "browser_download_url": "{base1}/dl/SHA256SUMS", "size": 90 }},
                    {{ "name": "SHA256SUMS.sig", "browser_download_url": "{base1}/dl/SHA256SUMS.sig", "size": 256 }}
                ]
            }}"#,
            payload.len()
        );
        let sums_missing_asset = b"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  other-platform.pkg\n".to_vec();
        let sums_missing_sig = sign_for_test(&sums_missing_asset);
        let gh_bytes_1 = gh_body_1.into_bytes();
        thread::spawn(move || {
            for _ in 0..3 {
                let Ok((mut stream, _)) = listener1.accept() else { break };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/");
                let body: &[u8] = if path == "/releases/latest" {
                    &gh_bytes_1
                } else if path == "/dl/SHA256SUMS" {
                    &sums_missing_asset
                } else if path == "/dl/SHA256SUMS.sig" {
                    &sums_missing_sig
                } else {
                    b""
                };
                let hdr = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });

        let rt = tauri::async_runtime::handle();
        let prefs = UpdatePreferences::default();
        let chk1 = rt
            .block_on(fetch_update_check_with_key(
                "1.0.0",
                &prefs,
                Some(&format!("{base1}/releases/latest")),
                true,
                TEST_PUB_PEM,
            ))
            .unwrap();
        let rel1 = chk1.release.unwrap();
        assert!(!rel1.signature_verified);
        assert!(rel1.expected_sha256.is_none());

        let tmp = std::env::temp_dir().join(format!("rh-upd-gh-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        assert!(
            rt.block_on(stream_download_and_verify(
                "1.0.0",
                &tmp,
                &rel1,
                None,
                Arc::new(AtomicBool::new(false)),
                true,
                |_| {},
            ))
            .is_err()
        );

        // Case 2: Signed SHA256SUMS explicitly covers `filename` -> signature_verified = true and download passes!
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let base2 = format!("http://127.0.0.1:{}", listener2.local_addr().unwrap().port());
        let gh_body_2 = format!(
            r#"{{
                "tag_name": "v1.0.5",
                "published_at": "2026-11-25T10:00:00Z",
                "html_url": "{base2}/releases/v1.0.5",
                "body": "release notes",
                "assets": [
                    {{ "name": "{filename}", "browser_download_url": "{base2}/dl/{filename}", "size": {} }},
                    {{ "name": "SHA256SUMS", "browser_download_url": "{base2}/dl/SHA256SUMS", "size": 90 }},
                    {{ "name": "SHA256SUMS.sig", "browser_download_url": "{base2}/dl/SHA256SUMS.sig", "size": 256 }}
                ]
            }}"#,
            payload.len()
        );
        let sums_ok = format!("{valid_sha}  {filename}\n").into_bytes();
        let sums_ok_sig = sign_for_test(&sums_ok);
        let gh_bytes_2 = gh_body_2.into_bytes();
        let dl_path = format!("/dl/{filename}");
        let payload_clone = payload.clone();
        thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener2.accept() else { break };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/");
                let body: &[u8] = if path == "/releases/latest" {
                    &gh_bytes_2
                } else if path == "/dl/SHA256SUMS" {
                    &sums_ok
                } else if path == "/dl/SHA256SUMS.sig" {
                    &sums_ok_sig
                } else if path == dl_path {
                    &payload_clone
                } else {
                    b""
                };
                let hdr = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });

        let chk2 = rt
            .block_on(fetch_update_check_with_key(
                "1.0.0",
                &prefs,
                Some(&format!("{base2}/releases/latest")),
                true,
                TEST_PUB_PEM,
            ))
            .unwrap();
        let rel2 = chk2.release.unwrap();
        assert!(rel2.signature_verified);
        assert_eq!(rel2.expected_sha256.as_deref(), Some(valid_sha.as_str()));
        let dl = rt
            .block_on(stream_download_and_verify(
                "1.0.0",
                &tmp,
                &rel2,
                None,
                Arc::new(AtomicBool::new(false)),
                true,
                |_| {},
            ))
            .unwrap();
        assert!(dl.signature_verified && dl.sha256_verified);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stalled_download_cancels_promptly_and_cleans_part_file() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let server = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let hdr = "HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(b"partial123");
                let _ = stream.flush();
                let _ = done_rx.recv_timeout(Duration::from_secs(5));
            }
        });

        let target = current_platform_target();
        let ext = if target.starts_with("macos") {
            "pkg"
        } else if target.starts_with("win") {
            "exe"
        } else {
            "deb"
        };
        let filename = format!("10RemoteHub-1.0.9-{target}-stalled.{ext}");
        let release = ReleaseInfo {
            version: "1.0.9".into(),
            published_at: String::new(),
            notes: String::new(),
            release_url: format!("http://{addr}/releases/v1.0.9"),
            asset_name: filename.clone(),
            download_url: format!("http://{addr}/dl/{filename}"),
            expected_sha256: Some("0".repeat(64)),
            checksums_url: None,
            signature_url: None,
            signature_verified: true,
            size_bytes: Some(4096),
        };

        let tmp = std::env::temp_dir().join(format!("rh-upd-cancel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let flag_bg = cancel_flag.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            flag_bg.store(true, Ordering::SeqCst);
        });

        let rt = tauri::async_runtime::handle();
        let started = Instant::now();
        let res = rt.block_on(stream_download_and_verify(
            "1.0.0",
            &tmp,
            &release,
            None,
            cancel_flag,
            true,
            |_| {},
        ));
        let elapsed = started.elapsed();
        let _ = done_tx.send(());
        let _ = server.join();

        let err = res.expect_err("stalled download must abort on cancel");
        assert!(err.contains("已取消下载"), "unexpected error: {err}");
        assert!(
            elapsed < Duration::from_secs(2),
            "cancellation should abort stalled chunk read promptly, took {elapsed:?}"
        );
        assert!(
            !tmp.join(format!("{filename}.part")).exists(),
            ".part file must be removed after cancel"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cancel_during_verifying_aborts_before_rename() {
        let payload = b"verified-installer-payload".to_vec();
        let valid_sha = hex_digest(&Sha256::digest(&payload));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = payload.clone();
        let server = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });

        let target = current_platform_target();
        let ext = if target.starts_with("macos") {
            "pkg"
        } else if target.starts_with("win") {
            "exe"
        } else {
            "deb"
        };
        let filename = format!("10RemoteHub-1.0.10-{target}-verify-cancel.{ext}");
        let release = ReleaseInfo {
            version: "1.0.10".into(),
            published_at: String::new(),
            notes: String::new(),
            release_url: format!("http://{addr}/releases/v1.0.10"),
            asset_name: filename.clone(),
            download_url: format!("http://{addr}/dl/{filename}"),
            expected_sha256: Some(valid_sha),
            checksums_url: None,
            signature_url: None,
            signature_verified: true,
            size_bytes: Some(payload.len() as u64),
        };

        let tmp = std::env::temp_dir().join(format!("rh-upd-vcancel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let flag_cb = cancel_flag.clone();
        let rt = tauri::async_runtime::handle();
        let res = rt.block_on(stream_download_and_verify(
            "1.0.0",
            &tmp,
            &release,
            None,
            cancel_flag,
            true,
            move |ev| {
                if ev.stage == "verifying" {
                    flag_cb.store(true, Ordering::SeqCst);
                }
            },
        ));
        let _ = server.join();
        let err = res.expect_err("cancel during verifying stage must abort before rename");
        assert!(err.contains("已取消下载"), "unexpected error: {err}");
        assert!(!tmp.join(&filename).exists(), "final file must not exist after cancel");
        assert!(!tmp.join(format!("{filename}.part")).exists(), ".part must be removed");
        let _ = fs::remove_dir_all(&tmp);
    }
}
