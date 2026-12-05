//! Opens and tracks isolated browser windows: a dedicated profile directory per window,
//! proxy settings, user agent, timezone hint, process tracking and graceful termination.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::model::{
    AuditStatus, BrowserEngine, BrowserProfile, BrowserWindow, EnvironmentCheckItem, GeoPrompt,
    MatchMode, ProxyMode, ProxyProtocol, WindowRunStatus, WindowRuntimeState,
};
use crate::network::ResolvedProxy;

/// Env var used on Windows (and supported cross-platform) so CCDuo itself can act as `BROWSER`
/// without `cmd.exe` quoting issues on OAuth `&` query parameters.
pub const CLI_BROWSER_LAUNCH_FILE_ENV: &str = "CCDUO_BROWSER_LAUNCH_FILE";

/// Metadata about the effective proxy bound to a running browser process at launch time.
#[derive(Debug, Clone, Default)]
pub struct LaunchProxyMeta {
    pub fingerprint: Option<String>,
    pub label: Option<String>,
    pub local_socks5_url: Option<String>,
}

/// Resolved exit-IP fingerprint hints passed into Chrome/Firefox launch & CLI browser launchers.
#[derive(Debug, Clone, Default)]
pub struct BrowserLaunchHints {
    pub timezone: Option<String>,
    pub country: Option<String>,
}

/// Outcome of `BrowserManager::launch_or_focus`.
#[derive(Debug, Clone, Copy)]
pub struct LaunchOutcome {
    #[allow(dead_code)]
    pub pid: Option<u32>,
    pub reused_existing: bool,
}

/// Launcher handle returned when preparing `BROWSER` for a Claude CLI command.
#[derive(Debug, Clone)]
pub struct CliBrowserLauncher {
    pub browser_env: String,
    pub config_file_env: Option<String>,
}

/// Serialized launch specification stored in `<data_dir>/launchers/<profile_key>.json`.
/// Never contains Shadowsocks passwords — only the local loopback bridge URL when SS is used.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundBrowserLaunchSpec {
    pub engine: BrowserEngine,
    pub exe: String,
    pub profile_dir: String,
    pub args: Vec<String>,
    pub tz_hint: Option<String>,
}

/// A launch that exits within this window with a failure status is reported as an error.
const STARTUP_GRACE: Duration = Duration::from_millis(700);
const STOP_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(150);
const MAX_DIR_ENTRIES: usize = 50_000;

struct TrackedProcess {
    child: Child,
    pid: u32,
    engine: BrowserEngine,
    proxy_meta: LaunchProxyMeta,
}

#[derive(Default)]
pub struct BrowserManager {
    running: HashMap<String, TrackedProcess>,
}

/// Resolves `<data_dir>/profiles/<profile_key>` while rejecting path traversal or invalid keys.
pub fn profile_dir(data_dir: &Path, profile_key: &str) -> Result<PathBuf, String> {
    let key = profile_key.trim();
    if key.is_empty()
        || key == "."
        || key == ".."
        || key.contains("..")
        || key.contains('/')
        || key.contains('\\')
        || key.contains('\0')
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("浏览器 Profile 标识无效".into());
    }
    Ok(data_dir.join("profiles").join(key))
}

pub fn remove_profile_dir(data_dir: &Path, profile_key: &str) -> Result<(), String> {
    let dir = profile_dir(data_dir, profile_key)?;
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("无法删除浏览器数据目录：{e}"))?;
    }
    Ok(())
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    if !path.is_dir() {
        return 0;
    }
    let mut total: u64 = 0;
    let mut stack = vec![path.to_path_buf()];
    let mut visited = 0usize;

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_DIR_ENTRIES {
                return total;
            }
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

pub fn detect_engine(engine: BrowserEngine) -> (bool, Option<String>) {
    let found = match engine {
        BrowserEngine::Chrome => find_executable(&chrome_candidates()),
        BrowserEngine::Firefox => find_executable(&firefox_candidates()),
    };
    match found {
        Some(path) => (true, Some(path.display().to_string())),
        None => (false, None),
    }
}

/// Evaluates the three core environment-hygiene guarantees for a browser window:
/// 1. Timezone & language alignment with exit IP
/// 2. WebRTC leak protection (both launch args and persisted profile config)
/// 3. IPv6 & DNS leak protection (real IPv6 egress probe + client/browser protections)
pub fn audit_window_environment(
    window: &BrowserWindow,
    profile_dir: &Path,
) -> Vec<EnvironmentCheckItem> {
    vec![
        audit_timezone_language(window, profile_dir),
        audit_webrtc(window, profile_dir),
        audit_ipv6_dns(window, profile_dir),
    ]
}

fn read_json_file(path: &Path) -> Option<serde_json::Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
}

fn audit_timezone_language(window: &BrowserWindow, profile_dir: &Path) -> EnvironmentCheckItem {
    let profile = &window.profile;
    let tz_match_ip = profile.timezone == MatchMode::Ip;
    let lang_match_ip = profile.language == MatchMode::Ip;
    let check = window.last_check.as_ref();

    if !tz_match_ip || !lang_match_ip {
        let mut disabled = Vec::new();
        if !tz_match_ip {
            disabled.push("时区");
        }
        if !lang_match_ip {
            disabled.push("语言");
        }
        return EnvironmentCheckItem {
            key: "timezone_language".into(),
            title: "时区与语言".into(),
            status: AuditStatus::Warn,
            summary: format!("{}未自动跟随代理地区", disabled.join("和")),
            detail: "建议在「环境设置」里开启按出口地区自动匹配，避免与当地时间和语言对不上。".into(),
        };
    }

    let Some(check) = check else {
        return EnvironmentCheckItem {
            key: "timezone_language".into(),
            title: "时区与语言".into(),
            status: AuditStatus::Warn,
            summary: "尚未检测出口地区".into(),
            detail: "点击「重新检测」或直接打开窗口，会自动同步代理所在地区的时区和网页语言。".into(),
        };
    };

    if !check.ok {
        return EnvironmentCheckItem {
            key: "timezone_language".into(),
            title: "时区与语言".into(),
            status: AuditStatus::Fail,
            summary: "网络不通，无法匹配地区".into(),
            detail: format!("最近一次检测失败：{}。请先检查代理是否可用。", check.message),
        };
    }

    let resolved_tz = crate::network::resolve_iana_timezone(
        check.country.as_deref(),
        check.region.as_deref(),
        check.city.as_deref(),
        check.timezone.as_deref(),
    );
    let expected_locale = check
        .country
        .as_deref()
        .map(crate::network::locale_for_country);

    match (resolved_tz, expected_locale) {
        (Some(tz), Some((primary, accept))) => {
            let synced = match profile.engine {
                BrowserEngine::Chrome => read_json_file(&profile_dir.join("Default/Preferences"))
                    .map(|prefs| {
                        prefs
                            .get("intl")
                            .and_then(|v| v.get("accept_languages"))
                            .and_then(|v| v.as_str())
                            == Some(accept)
                    })
                    .unwrap_or(true),
                BrowserEngine::Firefox => fs::read_to_string(profile_dir.join("user.js"))
                    .map(|content| content.contains(&format!("\"intl.accept_languages\", \"{accept}\"")))
                    .unwrap_or(true),
            };
            let detail = if synced {
                "窗口时间和网页语言都会自动跟随代理所在地区，不会暴露本机时区。".to_string()
            } else {
                "已获取最新出口地区，下次重新打开这个窗口时会自动同步当地语言。".to_string()
            };
            EnvironmentCheckItem {
                key: "timezone_language".into(),
                title: "时区与语言".into(),
                status: AuditStatus::Pass,
                summary: format!("{tz} · {primary}"),
                detail,
            }
        }
        _ => EnvironmentCheckItem {
            key: "timezone_language".into(),
            title: "时区与语言".into(),
            status: AuditStatus::Warn,
            summary: "未能识别出口所在地区".into(),
            detail: "当前测速渠道未返回完整地区信息，建议切换检测渠道后重试。".into(),
        },
    }
}

fn audit_webrtc(window: &BrowserWindow, profile_dir: &Path) -> EnvironmentCheckItem {
    let disk_ok = match window.profile.engine {
        BrowserEngine::Chrome => read_json_file(&profile_dir.join("Default/Preferences"))
            .map(|prefs| {
                let webrtc = prefs.get("webrtc");
                webrtc
                    .and_then(|w| w.get("ip_handling_policy"))
                    .and_then(|v| v.as_str())
                    == Some("disable_non_proxied_udp")
                    && webrtc
                        .and_then(|w| w.get("nonproxied_udp_enabled"))
                        .and_then(|v| v.as_bool())
                        == Some(false)
                    && webrtc
                        .and_then(|w| w.get("multiple_routes_enabled"))
                        .and_then(|v| v.as_bool())
                        == Some(false)
            })
            .unwrap_or(true),
        BrowserEngine::Firefox => fs::read_to_string(profile_dir.join("user.js"))
            .map(|content| {
                content.contains("\"media.peerconnection.enabled\", false")
                    && content.contains("\"media.peerconnection.ice.proxy_only_if_behind_proxy\", true")
            })
            .unwrap_or(true),
    };

    if disk_ok {
        EnvironmentCheckItem {
            key: "webrtc".into(),
            title: "真实 IP 保护".into(),
            status: AuditStatus::Pass,
            summary: "已开启防泄露保护".into(),
            detail: "已限制网页探测本机真实网络地址，防止绕过代理暴露本地 IP。".into(),
        }
    } else {
        EnvironmentCheckItem {
            key: "webrtc".into(),
            title: "真实 IP 保护".into(),
            status: AuditStatus::Warn,
            summary: "重启窗口后生效".into(),
            detail: "检测到旧窗口的防泄露配置不完整，关闭并重新打开窗口后会自动补齐。".into(),
        }
    }
}

fn audit_ipv6_dns(window: &BrowserWindow, profile_dir: &Path) -> EnvironmentCheckItem {
    let profile = &window.profile;
    if !profile.disable_ipv6 {
        return EnvironmentCheckItem {
            key: "ipv6_dns".into(),
            title: "IPv6 与出口纯净度".into(),
            status: AuditStatus::Fail,
            summary: "未关闭 IPv6".into(),
            detail: "建议在「环境设置」中关闭 IPv6，避免部分请求绕过代理或导致地区识别异常。".into(),
        };
    }

    let check = window.last_check.as_ref();
    if let Some(v6) = check.and_then(|c| c.exit_ipv6.as_deref()) {
        return EnvironmentCheckItem {
            key: "ipv6_dns".into(),
            title: "IPv6 与出口纯净度".into(),
            status: AuditStatus::Fail,
            summary: format!("检测到 IPv6 出口（{v6}）"),
            detail: "当前代理服务器本身开启了 IPv6 出口，建议在代理服务端关闭 IPv6 以避免异常。".into(),
        };
    }

    let browser_disk_ok = match profile.engine {
        BrowserEngine::Chrome => {
            let ls_ok = read_json_file(&profile_dir.join("Local State"))
                .map(|ls| {
                    ls.get("dns_over_https")
                        .and_then(|v| v.get("mode"))
                        .and_then(|v| v.as_str())
                        == Some("off")
                        && ls
                            .get("async_dns")
                            .and_then(|v| v.get("enabled"))
                            .and_then(|v| v.as_bool())
                            == Some(false)
                })
                .unwrap_or(true);
            let prefs_ok = read_json_file(&profile_dir.join("Default/Preferences"))
                .map(|pr| {
                    pr.get("net")
                        .and_then(|v| v.get("network_prediction_options"))
                        .and_then(|v| v.as_i64())
                        == Some(2)
                })
                .unwrap_or(true);
            ls_ok && prefs_ok
        }
        BrowserEngine::Firefox => fs::read_to_string(profile_dir.join("user.js"))
            .map(|content| {
                content.contains("\"network.dns.disableIPv6\", true")
                    && content.contains("\"network.http.http3.enable\", false")
            })
            .unwrap_or(true),
    };

    if window.proxy.mode == ProxyMode::System {
        return EnvironmentCheckItem {
            key: "ipv6_dns".into(),
            title: "IPv6 与出口纯净度".into(),
            status: AuditStatus::Warn,
            summary: "当前直连本机网络".into(),
            detail: "未绑定独立代理，窗口将直接使用本机网络出口；建议为窗口配置专属代理。".into(),
        };
    }

    let Some(check) = check else {
        return EnvironmentCheckItem {
            key: "ipv6_dns".into(),
            title: "IPv6 与出口纯净度".into(),
            status: AuditStatus::Warn,
            summary: "尚未检查 IPv6 出口".into(),
            detail: "点击右上角「重新检测」，确认当前代理只走 IPv4 且不会暴露 IPv6。".into(),
        };
    };

    if !check.ok {
        return EnvironmentCheckItem {
            key: "ipv6_dns".into(),
            title: "IPv6 与出口纯净度".into(),
            status: AuditStatus::Fail,
            summary: "代理无法连接".into(),
            detail: format!("检测失败：{}。", check.message),
        };
    }

    if !check.ipv6_checked {
        return EnvironmentCheckItem {
            key: "ipv6_dns".into(),
            title: "IPv6 与出口纯净度".into(),
            status: AuditStatus::Warn,
            summary: "尚未检查 IPv6 出口".into(),
            detail: "这是较早之前的检测记录；点击右上角「重新检测」即可补充验证 IPv6 出口。".into(),
        };
    }

    if !browser_disk_ok {
        return EnvironmentCheckItem {
            key: "ipv6_dns".into(),
            title: "IPv6 与出口纯净度".into(),
            status: AuditStatus::Warn,
            summary: "重启窗口后生效".into(),
            detail: "代理出口未暴露 IPv6，但旧窗口的防泄露配置待更新，关闭并重开窗口即可生效。".into(),
        };
    }

    let v4_text = check.exit_ip.as_deref().unwrap_or("IPv4");
    EnvironmentCheckItem {
        key: "ipv6_dns".into(),
        title: "IPv6 与出口纯净度".into(),
        status: AuditStatus::Pass,
        summary: format!("仅走 IPv4 出口（{v4_text}）"),
        detail: "实测未暴露 IPv6 地址，网页请求与域名解析均走代理，不泄露本地网络。".into(),
    }
}

pub(crate) fn is_valid_iana_timezone(tz: &str) -> bool {
    let trimmed = tz.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 64
        && !trimmed.starts_with('/')
        && !trimmed.contains("..")
        && !trimmed.contains(':')
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '+' | '-' | '.'))
}

impl BrowserManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks tracked child processes and returns `profile_key`s of any that exited on their own.
    pub fn reap_exited(&mut self) -> Vec<String> {
        let mut exited = Vec::new();
        self.running.retain(|key, tracked| match tracked.child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) | Err(_) => {
                exited.push(key.clone());
                false
            }
        });
        exited
    }

    pub fn detect_running_pid(
        &mut self,
        profile_key: &str,
        dir: &Path,
        engine: BrowserEngine,
    ) -> Option<u32> {
        if let Some(tracked) = self.running.get_mut(profile_key) {
            match tracked.child.try_wait() {
                Ok(None) => return Some(tracked.pid),
                Ok(Some(_)) | Err(_) => {
                    self.running.remove(profile_key);
                }
            }
        }
        detect_external_lock_pid(dir, engine)
    }

    pub fn runtime_state(
        &mut self,
        window: &BrowserWindow,
        data_dir: &Path,
        saved_proxy_fingerprint: Option<&str>,
        saved_is_ss: bool,
    ) -> WindowRuntimeState {
        let dir = profile_dir(data_dir, &window.profile_key)
            .unwrap_or_else(|_| data_dir.join("profiles").join(&window.id));
        let profile_exists = dir.is_dir();
        let profile_size_bytes = if profile_exists { dir_size_bytes(&dir) } else { 0 };
        let (browser_installed, browser_path) = detect_engine(window.profile.engine);
        let pid = self.detect_running_pid(&window.profile_key, &dir, window.profile.engine);
        let status = if pid.is_some() {
            WindowRunStatus::Running
        } else {
            WindowRunStatus::Stopped
        };

        let (local_socks5_url, active_proxy_label, proxy_restart_required) = if pid.is_some() {
            if let Some(tracked) = self.running.get(&window.profile_key) {
                let restart = tracked.proxy_meta.fingerprint.as_deref() != saved_proxy_fingerprint;
                (
                    tracked.proxy_meta.local_socks5_url.clone(),
                    tracked.proxy_meta.label.clone(),
                    restart,
                )
            } else {
                // Externally running browser discovered after CCDuo restart: never claim a new bridge is attached.
                (
                    None,
                    Some("重启前已运行（代理以原启动参数为准）".into()),
                    saved_is_ss,
                )
            }
        } else {
            (None, None, false)
        };

        let audit = audit_window_environment(window, &dir);

        WindowRuntimeState {
            window_id: window.id.clone(),
            status,
            pid,
            profile_dir: dir.display().to_string(),
            profile_exists,
            profile_size_bytes,
            browser_installed,
            browser_path,
            local_socks5_url,
            active_proxy_label,
            proxy_restart_required,
            audit,
        }
    }

    pub fn focus_if_running(
        &mut self,
        profile_key: &str,
        engine: BrowserEngine,
        data_dir: &Path,
    ) -> Result<Option<u32>, String> {
        let dir = profile_dir(data_dir, profile_key)?;
        if let Some(pid) = self.detect_running_pid(profile_key, &dir, engine) {
            let _ = focus_pid(pid);
            return Ok(Some(pid));
        }
        Ok(None)
    }

    pub fn launch_or_focus(
        &mut self,
        profile_key: &str,
        profile: &BrowserProfile,
        proxy: Option<&ResolvedProxy>,
        proxy_meta: LaunchProxyMeta,
        hints: &BrowserLaunchHints,
        data_dir: &Path,
    ) -> Result<LaunchOutcome, String> {
        let dir = profile_dir(data_dir, profile_key)?;
        if let Some(pid) = self.detect_running_pid(profile_key, &dir, profile.engine) {
            let _ = focus_pid(pid);
            return Ok(LaunchOutcome {
                pid: Some(pid),
                reused_existing: true,
            });
        }

        fs::create_dir_all(&dir).map_err(|e| format!("无法创建窗口数据目录：{e}"))?;

        let (exe, args) = match profile.engine {
            BrowserEngine::Chrome => {
                let source = find_executable(&chrome_candidates())
                    .ok_or("未找到 Google Chrome，请确认已安装。")?;
                let exe = resolve_branded_browser_executable(BrowserEngine::Chrome, &source, data_dir);
                (exe, chrome_args(profile, proxy, hints, &dir, true)?)
            }
            BrowserEngine::Firefox => {
                let source = find_executable(&firefox_candidates())
                    .ok_or("未找到 Firefox，请确认已安装。")?;
                let exe = resolve_branded_browser_executable(BrowserEngine::Firefox, &source, data_dir);
                (exe, firefox_args(profile, proxy, hints, &dir, true)?)
            }
        };

        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        if profile.timezone == MatchMode::Ip {
            if let Some(tz) = hints.timezone.as_deref().map(str::trim).filter(|s| is_valid_iana_timezone(s)) {
                cmd.env("TZ", tz);
            }
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("无法启动浏览器（{}）：{e}", exe.display()))?;
        let pid = child.id();

        thread::sleep(STARTUP_GRACE);
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => {
                Err(format!("浏览器进程启动后立即退出（{status}）"))
            }
            Ok(Some(_)) => Ok(LaunchOutcome {
                pid: self.detect_running_pid(profile_key, &dir, profile.engine),
                reused_existing: false,
            }),
            Ok(None) | Err(_) => {
                self.running.insert(
                    profile_key.to_string(),
                    TrackedProcess {
                        child,
                        pid,
                        engine: profile.engine,
                        proxy_meta,
                    },
                );
                Ok(LaunchOutcome {
                    pid: Some(pid),
                    reused_existing: false,
                })
            }
        }
    }

    pub fn stop(
        &mut self,
        profile_key: &str,
        data_dir: &Path,
        engine: BrowserEngine,
    ) -> Result<(), String> {
        let dir = profile_dir(data_dir, profile_key)?;
        let Some(pid) = self.detect_running_pid(profile_key, &dir, engine) else {
            self.running.remove(profile_key);
            return Ok(());
        };

        let effective_engine = self
            .running
            .get(profile_key)
            .map(|t| t.engine)
            .unwrap_or(engine);
        send_graceful_terminate(pid);

        let deadline = Instant::now() + STOP_WAIT_TIMEOUT;
        while Instant::now() < deadline {
            if let Some(tracked) = self.running.get_mut(profile_key) {
                match tracked.child.try_wait() {
                    Ok(Some(_)) | Err(_) => {
                        self.running.remove(profile_key);
                        return Ok(());
                    }
                    Ok(None) => {}
                }
            } else if !is_browser_pid_alive(pid, effective_engine) {
                return Ok(());
            }
            thread::sleep(STOP_POLL_INTERVAL);
        }

        if let Some(mut tracked) = self.running.remove(profile_key) {
            let _ = tracked.child.kill();
            let _ = tracked.child.wait();
        } else {
            force_terminate(pid);
        }
        Ok(())
    }
}

#[cfg(unix)]
pub(crate) fn parse_chromium_lock_pid(target: &str) -> Option<u32> {
    target.rsplit_once('-').and_then(|(_, pid)| pid.trim().parse::<u32>().ok())
}

#[cfg(unix)]
pub(crate) fn parse_firefox_lock_pid(target: &str) -> Option<u32> {
    target.rsplit_once('+').and_then(|(_, pid)| pid.trim().parse::<u32>().ok())
}

#[cfg(unix)]
fn detect_external_lock_pid(dir: &Path, engine: BrowserEngine) -> Option<u32> {
    let pid = match engine {
        BrowserEngine::Chrome => {
            let target = fs::read_link(dir.join("SingletonLock")).ok()?;
            parse_chromium_lock_pid(&target.to_string_lossy())?
        }
        BrowserEngine::Firefox => {
            let target = fs::read_link(dir.join("lock")).ok()?;
            parse_firefox_lock_pid(&target.to_string_lossy())?
        }
    };
    is_browser_pid_alive(pid, engine).then_some(pid)
}

#[cfg(not(unix))]
fn detect_external_lock_pid(_dir: &Path, _engine: BrowserEngine) -> Option<u32> {
    None
}

#[cfg(unix)]
fn is_browser_pid_alive(pid: u32, engine: BrowserEngine) -> bool {
    let Ok(output) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let cmdline = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    if cmdline.trim().is_empty() {
        return false;
    }
    match engine {
        BrowserEngine::Chrome => cmdline.contains("chrome") || cmdline.contains("chromium"),
        BrowserEngine::Firefox => cmdline.contains("firefox"),
    }
}

#[cfg(windows)]
fn is_browser_pid_alive(pid: u32, _engine: BrowserEngine) -> bool {
    let Ok(output) = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.contains(&pid.to_string())
}

#[cfg(not(any(unix, windows)))]
fn is_browser_pid_alive(_pid: u32, _engine: BrowserEngine) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn focus_pid(pid: u32) -> Result<(), String> {
    let script = format!(
        "tell application \"System Events\" to set frontmost of every process whose unix id is {pid} to true"
    );
    let _ = Command::new("osascript")
        .args(["-e", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    Ok(())
}

#[cfg(target_os = "windows")]
fn focus_pid(pid: u32) -> Result<(), String> {
    let script = format!("(New-Object -ComObject WScript.Shell).AppActivate({pid}) | Out-Null");
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn focus_pid(_pid: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn send_graceful_terminate(pid: u32) {
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(windows)]
fn send_graceful_terminate(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(any(unix, windows)))]
fn send_graceful_terminate(_pid: u32) {}

#[cfg(unix)]
fn force_terminate(pid: u32) {
    let _ = Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(windows)]
fn force_terminate(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(any(unix, windows)))]
fn force_terminate(_pid: u32) {}

fn resolve_launch_locales(
    profile: &BrowserProfile,
    hints: &BrowserLaunchHints,
) -> (Option<&'static str>, Option<&'static str>) {
    let Some(cc) = hints.country.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    let (primary, accept) = crate::network::locale_for_country(cc);
    let ui_lang = (profile.ui_language == MatchMode::Ip || profile.language == MatchMode::Ip).then_some(primary);
    let accept_langs = (profile.language == MatchMode::Ip).then_some(accept);
    (ui_lang, accept_langs)
}

fn chrome_args(
    profile: &BrowserProfile,
    proxy: Option<&ResolvedProxy>,
    hints: &BrowserLaunchHints,
    dir: &Path,
    include_startup_urls: bool,
) -> Result<Vec<String>, String> {
    let (ui_lang, accept_langs) = resolve_launch_locales(profile, hints);
    sync_chrome_preferences(profile, accept_langs, dir)?;
    let mut args = vec![
        format!("--user-data-dir={}", dir.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        // Block non-proxied UDP / STUN WebRTC IP discovery leaks.
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
    ];
    if profile.disable_ipv6 {
        // Prevent QUIC/UDP bypasses outside TCP SOCKS5 proxies.
        args.push("--disable-quic".into());
    }
    if include_startup_urls {
        args.push("--new-window".into());
    }
    if let Some(lang) = ui_lang {
        args.push(format!("--lang={lang}"));
    }
    if let Some(accept) = accept_langs {
        args.push(format!("--accept-lang={accept}"));
    }
    if !profile.user_agent.trim().is_empty() {
        args.push(format!("--user-agent={}", profile.user_agent.trim()));
    }
    if let Some(p) = proxy {
        // Chrome resolves hostnames on the proxy side for SOCKS5 (ATYP=DOMAINNAME),
        // keeping DNS on the proxy without triggering Chrome's unsupported-flag banner
        // caused by `--host-resolver-rules`.
        args.push(format!("--proxy-server={}", p.chrome_arg()));
    }
    if !profile.sound {
        args.push("--mute-audio".into());
    }
    if include_startup_urls {
        args.extend(profile.startup_urls.iter().cloned());
    }
    Ok(args)
}

/// Merges CCDuo-managed language, WebRTC leak protection, and geolocation defaults into
/// `<profile_dir>/Default/Preferences` while preserving all existing Chrome profile state.
fn sync_chrome_preferences(
    profile: &BrowserProfile,
    accept_langs: Option<&str>,
    dir: &Path,
) -> Result<(), String> {
    let default_dir = dir.join("Default");
    let prefs_path = default_dir.join("Preferences");
    fs::create_dir_all(&default_dir).map_err(|e| e.to_string())?;

    let mut root = if prefs_path.is_file() {
        match fs::read_to_string(&prefs_path)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        {
            Some(v) if v.is_object() => v,
            _ => serde_json::json!({}),
        }
    } else {
        serde_json::json!({})
    };

    fn ensure_obj<'a>(
        parent: &'a mut serde_json::Value,
        key: &str,
    ) -> &'a mut serde_json::Map<String, serde_json::Value> {
        let map = parent.as_object_mut().expect("root is object");
        if !map.get(key).is_some_and(|v| v.is_object()) {
            map.insert(key.to_string(), serde_json::Value::Object(serde_json::Map::new()));
        }
        map.get_mut(key).and_then(|v| v.as_object_mut()).expect("inserted object")
    }

    fn ensure_nested_obj<'a>(
        parent: &'a mut serde_json::Map<String, serde_json::Value>,
        key: &str,
    ) -> &'a mut serde_json::Map<String, serde_json::Value> {
        if !parent.get(key).is_some_and(|v| v.is_object()) {
            parent.insert(key.to_string(), serde_json::Value::Object(serde_json::Map::new()));
        }
        parent
            .get_mut(key)
            .and_then(|v| v.as_object_mut())
            .expect("inserted object")
    }

    {
        let browser = ensure_obj(&mut root, "browser");
        browser.insert("check_default_browser".into(), serde_json::Value::Bool(false));
    }
    {
        let webrtc = ensure_obj(&mut root, "webrtc");
        webrtc.insert("ip_handling_policy".into(), serde_json::json!("disable_non_proxied_udp"));
        webrtc.insert("multiple_routes_enabled".into(), serde_json::Value::Bool(false));
        webrtc.insert("nonproxied_udp_enabled".into(), serde_json::Value::Bool(false));
    }
    if profile.disable_ipv6 {
        let doh = ensure_obj(&mut root, "dns_over_https");
        doh.insert("mode".into(), serde_json::json!("off"));
        let net = ensure_obj(&mut root, "net");
        net.insert("network_prediction_options".into(), serde_json::json!(2));
    }
    if let Some(langs) = accept_langs {
        let intl = ensure_obj(&mut root, "intl");
        intl.insert("accept_languages".into(), serde_json::json!(langs));
        intl.insert("selected_languages".into(), serde_json::json!(langs));
    }

    let geo = match profile.geo_prompt {
        GeoPrompt::Allow => Some(1),
        GeoPrompt::Block => Some(2),
        GeoPrompt::Ask => None,
    };
    if let Some(value) = geo {
        let prof_obj = ensure_obj(&mut root, "profile");
        let settings = ensure_nested_obj(prof_obj, "default_content_setting_values");
        settings.insert("geolocation".into(), serde_json::json!(value));
    }

    let tmp = default_dir.join("Preferences.ccduo.tmp");
    fs::write(&tmp, root.to_string()).map_err(|e| format!("无法写入 Chrome 配置：{e}"))?;
    fs::rename(&tmp, &prefs_path).map_err(|e| format!("无法更新 Chrome 配置：{e}"))?;

    // Chromium reads `dns_over_https` and `async_dns` from profile-root `Local State`.
    // Writing them there disables DoH and Chromium's built-in async DNS client cleanly
    // without triggering any unsupported command-line flag banner.
    if profile.disable_ipv6 {
        let local_state_path = dir.join("Local State");
        let mut local_state = if local_state_path.is_file() {
            match fs::read_to_string(&local_state_path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            {
                Some(v) if v.is_object() => v,
                _ => serde_json::json!({}),
            }
        } else {
            serde_json::json!({})
        };
        {
            let doh = ensure_obj(&mut local_state, "dns_over_https");
            doh.insert("mode".into(), serde_json::json!("off"));
        }
        {
            let async_dns = ensure_obj(&mut local_state, "async_dns");
            async_dns.insert("enabled".into(), serde_json::Value::Bool(false));
        }
        let ls_tmp = dir.join("Local State.ccduo.tmp");
        fs::write(&ls_tmp, local_state.to_string())
            .map_err(|e| format!("无法写入 Chrome Local State：{e}"))?;
        fs::rename(&ls_tmp, &local_state_path)
            .map_err(|e| format!("无法更新 Chrome Local State：{e}"))?;
    }
    Ok(())
}

fn firefox_args(
    profile: &BrowserProfile,
    proxy: Option<&ResolvedProxy>,
    hints: &BrowserLaunchHints,
    dir: &Path,
    include_startup_urls: bool,
) -> Result<Vec<String>, String> {
    write_firefox_user_js(profile, proxy, hints, dir)?;
    // Omit `-no-remote` so subsequent CLI `BROWSER` invocations targeting the same `-profile`
    // can open OAuth/URLs as a new tab inside the already-running bound Firefox window.
    let mut args = vec!["-profile".to_string(), dir.display().to_string()];
    if include_startup_urls {
        args.push("-new-instance".into());
        args.extend(profile.startup_urls.iter().cloned());
    }
    Ok(args)
}

/// `user.js` is re-applied by Firefox on every start, so settings stay in sync with CCDuo.
/// Always disables WebRTC leaks, aligns locale with exit IP when enabled, and clears conflicting
/// proxy fields so switching an existing profile between HTTP, SOCKS5/SS, and System works cleanly.
fn write_firefox_user_js(
    profile: &BrowserProfile,
    proxy: Option<&ResolvedProxy>,
    hints: &BrowserLaunchHints,
    dir: &Path,
) -> Result<(), String> {
    let mut prefs: Vec<(String, String)> = vec![
        ("browser.shell.checkDefaultBrowser".into(), "false".into()),
        ("browser.aboutwelcome.enabled".into(), "false".into()),
        // Disable WebRTC completely in Firefox to prevent local/public IP leaks.
        ("media.peerconnection.enabled".into(), "false".into()),
        ("media.peerconnection.ice.proxy_only_if_behind_proxy".into(), "true".into()),
        ("media.peerconnection.ice.no_host".into(), "true".into()),
        ("media.peerconnection.ice.default_address_only".into(), "true".into()),
        // Strictly disable IPv6 & HTTP/3 QUIC when disable_ipv6 is enabled.
        ("network.dns.disableIPv6".into(), if profile.disable_ipv6 { "true" } else { "false" }.into()),
        ("network.http.http3.enable".into(), if profile.disable_ipv6 { "false" } else { "true" }.into()),
    ];
    let quote = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());

    let (ui_lang, accept_langs) = resolve_launch_locales(profile, hints);
    if let Some(langs) = accept_langs {
        prefs.push(("intl.accept_languages".into(), quote(langs)));
    }
    if let Some(lang) = ui_lang {
        prefs.push(("intl.locale.requested".into(), quote(lang)));
    }

    if !profile.user_agent.trim().is_empty() {
        prefs.push(("general.useragent.override".into(), quote(profile.user_agent.trim())));
    }
    match proxy {
        None => {
            prefs.push(("network.proxy.type".into(), "5".into())); // system
            prefs.push(("network.proxy.socks".into(), quote("")));
            prefs.push(("network.proxy.socks_port".into(), "0".into()));
            prefs.push(("network.proxy.http".into(), quote("")));
            prefs.push(("network.proxy.http_port".into(), "0".into()));
            prefs.push(("network.proxy.ssl".into(), quote("")));
            prefs.push(("network.proxy.ssl_port".into(), "0".into()));
        }
        Some(p) => {
            prefs.push(("network.proxy.type".into(), "1".into()));
            match p.protocol {
                ProxyProtocol::Socks5 | ProxyProtocol::Ss => {
                    prefs.push(("network.proxy.socks".into(), quote(&p.host)));
                    prefs.push(("network.proxy.socks_port".into(), p.port.to_string()));
                    prefs.push(("network.proxy.socks_version".into(), "5".into()));
                    prefs.push(("network.proxy.socks_remote_dns".into(), "true".into()));
                    prefs.push(("network.proxy.http".into(), quote("")));
                    prefs.push(("network.proxy.http_port".into(), "0".into()));
                    prefs.push(("network.proxy.ssl".into(), quote("")));
                    prefs.push(("network.proxy.ssl_port".into(), "0".into()));
                }
                ProxyProtocol::Http | ProxyProtocol::Https => {
                    prefs.push(("network.proxy.socks".into(), quote("")));
                    prefs.push(("network.proxy.socks_port".into(), "0".into()));
                    for key in ["http", "ssl"] {
                        prefs.push((format!("network.proxy.{key}"), quote(&p.host)));
                        prefs.push((format!("network.proxy.{key}_port"), p.port.to_string()));
                    }
                }
            }
        }
    }
    let geo = match profile.geo_prompt {
        GeoPrompt::Ask => 0,
        GeoPrompt::Allow => 1,
        GeoPrompt::Block => 2,
    };
    prefs.push(("permissions.default.geo".into(), geo.to_string()));
    if !profile.sound {
        prefs.push(("media.volume_scale".into(), quote("0.0")));
    }

    let body: String = prefs.iter().map(|(k, v)| format!("user_pref(\"{k}\", {v});\n")).collect();
    fs::write(dir.join("user.js"), body).map_err(|e| format!("无法写入 Firefox 配置：{e}"))
}

pub fn validate_open_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || !(trimmed.starts_with("http://") || trimmed.starts_with("https://"))
    {
        return Err("仅允许打开 http:// 或 https:// 链接".into());
    }
    Ok(trimmed.to_string())
}

fn launcher_paths(data_dir: &Path, profile_key: &str) -> Result<(PathBuf, PathBuf), String> {
    // Reuse profile_dir's strict validation on `profile_key`.
    let _ = profile_dir(data_dir, profile_key)?;
    let dir = data_dir.join("launchers");
    let key = profile_key.trim();
    Ok((dir.join(format!("{key}.sh")), dir.join(format!("{key}.json"))))
}

#[cfg(unix)]
fn posix_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Generates (or updates) a dedicated per-profile browser launcher so Claude Code CLI
/// opens OAuth and web links inside the account's bound isolated browser instead of the system browser.
pub fn write_cli_browser_launcher(
    data_dir: &Path,
    profile_key: &str,
    profile: &BrowserProfile,
    proxy: Option<&ResolvedProxy>,
    hints: &BrowserLaunchHints,
) -> Result<Option<CliBrowserLauncher>, String> {
    let dir = profile_dir(data_dir, profile_key)?;
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建窗口数据目录：{e}"))?;

    let (exe, args) = match profile.engine {
        BrowserEngine::Chrome => {
            let Some(source) = find_executable(&chrome_candidates()) else {
                return Ok(None);
            };
            let exe = resolve_branded_browser_executable(BrowserEngine::Chrome, &source, data_dir);
            (exe, chrome_args(profile, proxy, hints, &dir, false)?)
        }
        BrowserEngine::Firefox => {
            let Some(source) = find_executable(&firefox_candidates()) else {
                return Ok(None);
            };
            let exe = resolve_branded_browser_executable(BrowserEngine::Firefox, &source, data_dir);
            (exe, firefox_args(profile, proxy, hints, &dir, false)?)
        }
    };

    let valid_tz = if profile.timezone == MatchMode::Ip {
        hints
            .timezone
            .as_deref()
            .map(str::trim)
            .filter(|s| is_valid_iana_timezone(s))
            .map(str::to_string)
    } else {
        None
    };

    let (sh_path, json_path) = launcher_paths(data_dir, profile_key)?;
    if let Some(parent) = json_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建启动器目录：{e}"))?;
    }

    let spec = BoundBrowserLaunchSpec {
        engine: profile.engine,
        exe: exe.display().to_string(),
        profile_dir: dir.display().to_string(),
        args: args.clone(),
        tz_hint: valid_tz.clone(),
    };
    let json_text = serde_json::to_string_pretty(&spec).map_err(|e| e.to_string())?;
    write_private_file(&json_path, json_text.as_bytes(), false)?;

    #[cfg(unix)]
    {
        let mut script = String::from("#!/bin/sh\n# Auto-generated by CCDuo. Do not edit manually.\nURL=\"$1\"\ncase \"$URL\" in\n  http://*|https://*) ;;\n  *) exit 1 ;;\nesac\n");
        if let Some(tz) = &valid_tz {
            script.push_str(&format!("export TZ={}\n", posix_single_quote(tz)));
        }
        let mut cmd_line = posix_single_quote(&exe.display().to_string());
        for arg in &args {
            cmd_line.push(' ');
            cmd_line.push_str(&posix_single_quote(arg));
        }
        if profile.engine == BrowserEngine::Chrome {
            cmd_line.push_str(" -- \"$URL\"");
        } else {
            cmd_line.push_str(" \"$URL\"");
        }
        cmd_line.push_str(" </dev/null >/dev/null 2>&1 &\nexit 0\n");
        script.push_str(&cmd_line);
        write_private_file(&sh_path, script.as_bytes(), true)?;
        Ok(Some(CliBrowserLauncher {
            browser_env: sh_path.display().to_string(),
            config_file_env: None,
        }))
    }

    #[cfg(not(unix))]
    {
        let _ = sh_path;
        let current_exe = std::env::current_exe().map_err(|e| format!("无法获取 CCDuo 路径：{e}"))?;
        Ok(Some(CliBrowserLauncher {
            browser_env: crate::runtime::clean_path_string(&current_exe),
            config_file_env: Some(crate::runtime::clean_path_string(&json_path)),
        }))
    }
}

pub fn remove_cli_browser_launcher(data_dir: &Path, profile_key: &str) {
    if let Ok((sh_path, json_path)) = launcher_paths(data_dir, profile_key) {
        let _ = fs::remove_file(sh_path);
        let _ = fs::remove_file(json_path);
    }
}

/// Entrypoint hook called from `main.rs` before Tauri initializes.
/// When `CCDUO_BROWSER_LAUNCH_FILE` is set in the environment, spawns the bound browser detached
/// for `argv[1]` and returns `Some(exit_code)`.
pub fn try_handle_cli_browser_open() -> Option<i32> {
    let config_path = std::env::var_os(CLI_BROWSER_LAUNCH_FILE_ENV)?;
    let url = std::env::args().nth(1)?;
    match open_url_from_launch_file(Path::new(&config_path), &url) {
        Ok(()) => Some(0),
        Err(err) => {
            eprintln!("[ccduo-browser] {err}");
            Some(1)
        }
    }
}

pub fn open_url_from_launch_file(config_path: &Path, raw_url: &str) -> Result<(), String> {
    let url = validate_open_url(raw_url)?;
    let text = fs::read_to_string(config_path).map_err(|e| format!("无法读取浏览器启动配置：{e}"))?;
    let spec: BoundBrowserLaunchSpec =
        serde_json::from_str(&text).map_err(|e| format!("浏览器启动配置无效：{e}"))?;

    let mut cmd = Command::new(&spec.exe);
    cmd.args(&spec.args);
    if spec.engine == BrowserEngine::Chrome {
        cmd.arg("--");
    }
    cmd.arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(tz) = spec.tz_hint.as_deref().filter(|s| is_valid_iana_timezone(s)) {
        cmd.env("TZ", tz);
    }
    let _child = cmd.spawn().map_err(|e| format!("无法启动绑定浏览器：{e}"))?;
    Ok(())
}

fn write_private_file(path: &Path, bytes: &[u8], executable: bool) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mode = if executable { 0o700 } else { 0o600 };
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(mode)
            .open(&tmp)
            .map_err(|e| format!("无法写入启动器文件：{e}"))?;
        file.write_all(bytes)
            .map_err(|e| format!("无法写入启动器文件：{e}"))?;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    {
        let _ = executable;
        fs::write(&tmp, bytes).map_err(|e| format!("无法写入启动器文件：{e}"))?;
    }
    fs::rename(&tmp, path).map_err(|e| format!("无法保存启动器文件：{e}"))
}

fn find_executable(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

#[cfg(target_os = "macos")]
const BROWSER_ICON_ICNS: &[u8] = include_bytes!("../icons/browser-icon.icns");

#[cfg(target_os = "macos")]
fn macos_app_bundle_parts(exe: &Path) -> Option<(PathBuf, PathBuf)> {
    // Expect `<App>.app/Contents/MacOS/<binary>`
    let macos_dir = exe.parent()?;
    if macos_dir.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let app_dir = contents_dir.parent()?;
    if app_dir.extension().and_then(|e| e.to_str()) != Some("app") {
        return None;
    }
    let rel_exe = exe.strip_prefix(app_dir).ok()?.to_path_buf();
    Some((app_dir.to_path_buf(), rel_exe))
}

#[cfg(target_os = "macos")]
fn macos_source_bundle_stamp(app_dir: &Path) -> Option<String> {
    let plist_meta = fs::metadata(app_dir.join("Contents/Info.plist")).ok()?;
    let mtime = plist_meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(format!(
        "v1|{}|{}|{}|{}",
        app_dir.display(),
        plist_meta.len(),
        mtime,
        BROWSER_ICON_ICNS.len()
    ))
}

#[cfg(target_os = "macos")]
fn is_managed_bundle_running(app_dir: &Path) -> bool {
    let needle = format!("{}/Contents/MacOS/", app_dir.display());
    Command::new("pgrep")
        .args(["-f", &needle])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(target_os = "macos")]
fn apply_macos_bundle_icon(icon_path: &Path, app_dir: &Path) -> bool {
    const JXA_SET_ICON: &str = r#"
ObjC.import('AppKit');
function run(argv) {
  var img = $.NSImage.alloc.initWithContentsOfFile($(argv[0]));
  if (!img || img.isNil()) return "ERR";
  return $.NSWorkspace.sharedWorkspace.setIconForFileOptions(img, $(argv[1]), 0) ? "OK" : "FAIL";
}
"#;
    Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", JXA_SET_ICON])
        .arg(icon_path)
        .arg(app_dir)
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "OK")
}

/// On macOS, maintains an APFS copy-on-write managed clone (`<data_dir>/runtime/CCDuo Chrome.app`)
/// of the installed browser with an intact vendor signature and a CCDuo-branded custom Dock icon
/// applied via macOS AppKit `NSWorkspace.setIcon`. Automatically refreshes when the source browser
/// updates (once no managed windows are running) and safely falls back to `source_exe` on any error.
#[cfg(target_os = "macos")]
fn resolve_branded_browser_executable(
    engine: BrowserEngine,
    source_exe: &Path,
    data_dir: &Path,
) -> PathBuf {
    let Some((src_app, rel_exe)) = macos_app_bundle_parts(source_exe) else {
        return source_exe.to_path_buf();
    };
    let Some(expected_stamp) = macos_source_bundle_stamp(&src_app) else {
        return source_exe.to_path_buf();
    };

    let runtime_dir = data_dir.join("runtime");
    let (bundle_name, stamp_name) = match engine {
        BrowserEngine::Chrome => ("CCDuo Chrome.app", ".ccduo-chrome.stamp"),
        BrowserEngine::Firefox => ("CCDuo Firefox.app", ".ccduo-firefox.stamp"),
    };
    let dst_app = runtime_dir.join(bundle_name);
    let dst_exe = dst_app.join(&rel_exe);
    let stamp_path = runtime_dir.join(stamp_name);

    if dst_exe.is_file()
        && fs::read_to_string(&stamp_path)
            .ok()
            .as_deref()
            .map(str::trim)
            == Some(expected_stamp.as_str())
    {
        return dst_exe;
    }

    // Never replace a managed bundle while a window launched from it is actively running.
    if dst_exe.is_file() && is_managed_bundle_running(&dst_app) {
        return dst_exe;
    }

    if fs::create_dir_all(&runtime_dir).is_err() {
        return source_exe.to_path_buf();
    }

    let icon_path = runtime_dir.join("ccduo-browser.icns");
    if fs::write(&icon_path, BROWSER_ICON_ICNS).is_err() {
        return source_exe.to_path_buf();
    }

    let staging_app = runtime_dir.join(format!(".staging-{bundle_name}"));
    let _ = fs::remove_dir_all(&staging_app);

    // APFS copy-on-write (`cp -cR`) keeps extra disk usage near zero while leaving the
    // upstream browser's Apple code signature completely untouched.
    let cloned = Command::new("/bin/cp")
        .arg("-cR")
        .arg(&src_app)
        .arg(&staging_app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());

    if !cloned || !staging_app.join(&rel_exe).is_file() {
        let _ = fs::remove_dir_all(&staging_app);
        return source_exe.to_path_buf();
    }

    if !apply_macos_bundle_icon(&icon_path, &staging_app) {
        let _ = fs::remove_dir_all(&staging_app);
        return source_exe.to_path_buf();
    }

    if dst_app.exists() && fs::remove_dir_all(&dst_app).is_err() {
        let _ = fs::remove_dir_all(&staging_app);
        return source_exe.to_path_buf();
    }
    if fs::rename(&staging_app, &dst_app).is_err() {
        let _ = fs::remove_dir_all(&staging_app);
        return source_exe.to_path_buf();
    }

    // Re-apply Finder custom icon after rename to ensure LaunchServices caches the final path.
    let _ = apply_macos_bundle_icon(&icon_path, &dst_app);
    let _ = fs::write(&stamp_path, &expected_stamp);

    if dst_exe.is_file() {
        dst_exe
    } else {
        source_exe.to_path_buf()
    }
}

#[cfg(not(target_os = "macos"))]
fn resolve_branded_browser_executable(
    _engine: BrowserEngine,
    source_exe: &Path,
    _data_dir: &Path,
) -> PathBuf {
    source_exe.to_path_buf()
}

fn in_path(names: &[&str]) -> Vec<PathBuf> {
    let Some(path) = std::env::var_os("PATH") else { return Vec::new() };
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .collect()
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

fn chrome_candidates() -> Vec<PathBuf> {
    let mut list = Vec::new();
    if cfg!(target_os = "macos") {
        let app = "Google Chrome.app/Contents/MacOS/Google Chrome";
        list.push(PathBuf::from("/Applications").join(app));
        if let Some(h) = home() {
            list.push(h.join("Applications").join(app));
        }
        list.push(PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium"));
    } else if cfg!(target_os = "windows") {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                list.push(PathBuf::from(base).join(r"Google\Chrome\Application\chrome.exe"));
            }
        }
    } else {
        list.extend(in_path(&["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]));
    }
    list
}

fn firefox_candidates() -> Vec<PathBuf> {
    let mut list = Vec::new();
    if cfg!(target_os = "macos") {
        let app = "Firefox.app/Contents/MacOS/firefox";
        list.push(PathBuf::from("/Applications").join(app));
        if let Some(h) = home() {
            list.push(h.join("Applications").join(app));
        }
    } else if cfg!(target_os = "windows") {
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var) {
                list.push(PathBuf::from(base).join(r"Mozilla Firefox\firefox.exe"));
            }
        }
    } else {
        list.extend(in_path(&["firefox"]));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("ccduo-browser-test-{label}-{nanos}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn profile_dir_rejects_traversal_and_invalid_keys() {
        let base = Path::new("/tmp/ccduo-data");
        assert_eq!(
            profile_dir(base, "win-personal").unwrap(),
            base.join("profiles").join("win-personal")
        );
        assert!(profile_dir(base, "").is_err());
        assert!(profile_dir(base, ".").is_err());
        assert!(profile_dir(base, "..").is_err());
        assert!(profile_dir(base, "../escape").is_err());
        assert!(profile_dir(base, "a/b").is_err());
        assert!(profile_dir(base, "a\\b").is_err());
        assert!(profile_dir(base, "bad key").is_err());
    }

    #[test]
    fn validates_iana_timezones() {
        assert!(is_valid_iana_timezone("America/Los_Angeles"));
        assert!(is_valid_iana_timezone("Asia/Tokyo"));
        assert!(is_valid_iana_timezone("UTC"));
        assert!(!is_valid_iana_timezone(""));
        assert!(!is_valid_iana_timezone("+08:00"));
        assert!(!is_valid_iana_timezone("/etc/passwd"));
        assert!(!is_valid_iana_timezone("../UTC"));
        assert!(!is_valid_iana_timezone("Asia/Tokyo;rm"));
    }

    #[test]
    fn dir_size_bytes_sums_files_safely() {
        let dir = temp_dir("dir-size");
        fs::write(dir.join("a.bin"), vec![0u8; 120]).unwrap();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub").join("b.bin"), vec![0u8; 30]).unwrap();
        assert_eq!(dir_size_bytes(&dir), 150);
        assert_eq!(dir_size_bytes(&dir.join("missing")), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn parses_browser_lock_pids() {
        assert_eq!(parse_chromium_lock_pid("macbook.local-48210"), Some(48210));
        assert_eq!(parse_chromium_lock_pid("my-host-name-9123"), Some(9123));
        assert_eq!(parse_chromium_lock_pid("invalid"), None);
        assert_eq!(parse_firefox_lock_pid("127.0.0.1:+67890"), Some(67890));
        assert_eq!(parse_firefox_lock_pid("invalid"), None);
    }

    #[test]
    fn validates_open_url_and_firefox_proxy_cleanup() {
        assert!(validate_open_url("https://claude.ai/oauth?a=1&b=2").is_ok());
        assert!(validate_open_url("http://127.0.0.1:8080/callback").is_ok());
        assert!(validate_open_url("file:///etc/passwd").is_err());
        assert!(validate_open_url("javascript:alert(1)").is_err());
        assert!(validate_open_url("--proxy-server=http://evil").is_err());

        let dir = temp_dir("ff-user-js");
        let profile = BrowserProfile {
            name: "ff-test".into(),
            os: crate::model::BrowserOs::Macos,
            os_version: "host".into(),
            engine: BrowserEngine::Firefox,
            engine_version: "installed".into(),
            user_agent: "Mozilla/5.0".into(),
            startup_urls: vec!["https://claude.ai/".into()],
            language: MatchMode::Ip,
            ui_language: MatchMode::Ip,
            timezone: MatchMode::Ip,
            geo_prompt: GeoPrompt::Block,
            geolocation: MatchMode::Ip,
            sound: true,
            disable_ipv6: true,
        };

        let hints = BrowserLaunchHints {
            timezone: Some("Pacific/Honolulu".into()),
            country: Some("US".into()),
        };

        let http_proxy = ResolvedProxy {
            protocol: ProxyProtocol::Http,
            host: "127.0.0.1".into(),
            port: 7890,
            username: String::new(),
            password: String::new(),
            cipher: String::new(),
            ip_version: crate::model::IpVersion::Ipv4,
            is_ss_bridge: false,
        };
        let args = firefox_args(&profile, Some(&http_proxy), &hints, &dir, true).unwrap();
        assert!(!args.iter().any(|a| a == "-no-remote"));
        let js_http = fs::read_to_string(dir.join("user.js")).unwrap();
        assert!(js_http.contains("network.proxy.http\", \"127.0.0.1\""));
        assert!(js_http.contains("media.peerconnection.enabled\", false"));
        assert!(js_http.contains("network.dns.disableIPv6\", true"));
        assert!(js_http.contains("network.http.http3.enable\", false"));
        assert!(js_http.contains("intl.accept_languages\", \"en-US,en\""));
        assert!(js_http.contains("intl.locale.requested\", \"en-US\""));

        // Switching to local SS SOCKS5 bridge must clear stale http/ssl entries and set socks_remote_dns
        let ss_bridge = ResolvedProxy::local_ss_bridge(51234);
        write_firefox_user_js(&profile, Some(&ss_bridge), &hints, &dir).unwrap();
        let js_socks = fs::read_to_string(dir.join("user.js")).unwrap();
        assert!(js_socks.contains("network.proxy.socks\", \"127.0.0.1\""));
        assert!(js_socks.contains("network.proxy.socks_port\", 51234"));
        assert!(js_socks.contains("network.proxy.socks_remote_dns\", true"));
        assert!(js_socks.contains("network.proxy.http\", \"\""));
        assert!(js_socks.contains("network.proxy.http_port\", 0"));
        assert!(js_socks.contains("network.proxy.ssl\", \"\""));
        assert!(js_socks.contains("network.proxy.ssl_port\", 0"));

        // Chrome args, Local State & Preferences merge (preserves existing user keys while enforcing WebRTC + locale + IPv6/QUIC)
        let chrome_dir = temp_dir("chrome-prefs");
        fs::create_dir_all(chrome_dir.join("Default")).unwrap();
        fs::write(
            chrome_dir.join("Local State"),
            r#"{"browser":{"enabled_labs_experiments":[]}}"#,
        )
        .unwrap();
        fs::write(
            chrome_dir.join("Default/Preferences"),
            r#"{"custom_user_key":"keep-me","intl":{"accept_languages":"zh-CN,zh"}}"#,
        )
        .unwrap();
        let mut chrome_profile = profile.clone();
        chrome_profile.engine = BrowserEngine::Chrome;
        chrome_profile.user_agent = String::new();
        let cargs = chrome_args(&chrome_profile, Some(&ss_bridge), &hints, &chrome_dir, true).unwrap();
        assert!(cargs.iter().any(|a| a == "--force-webrtc-ip-handling-policy=disable_non_proxied_udp"));
        assert!(cargs.iter().any(|a| a == "--disable-quic"));
        assert!(!cargs.iter().any(|a| a.starts_with("--host-resolver-rules=")));
        assert!(cargs.iter().any(|a| a == "--lang=en-US"));
        assert!(cargs.iter().any(|a| a == "--accept-lang=en-US,en"));
        assert!(!cargs.iter().any(|a| a.starts_with("--user-agent=")));
        let merged: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(chrome_dir.join("Default/Preferences")).unwrap()).unwrap();
        assert_eq!(merged["custom_user_key"], "keep-me");
        assert_eq!(merged["intl"]["accept_languages"], "en-US,en");
        assert_eq!(merged["webrtc"]["ip_handling_policy"], "disable_non_proxied_udp");
        assert_eq!(merged["webrtc"]["nonproxied_udp_enabled"], false);
        assert_eq!(merged["dns_over_https"]["mode"], "off");
        assert_eq!(merged["net"]["network_prediction_options"], 2);
        assert!(merged["browser"].get("theme").is_none());
        let merged_ls: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(chrome_dir.join("Local State")).unwrap()).unwrap();
        assert!(merged_ls["browser"].is_object());
        assert_eq!(merged_ls["dns_over_https"]["mode"], "off");
        assert_eq!(merged_ls["async_dns"]["enabled"], false);

        let _ = fs::remove_dir_all(&chrome_dir);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_branded_bundle_parses_clones_applies_icon_and_caches_stamp() {
        assert!(macos_app_bundle_parts(Path::new("/usr/local/bin/chromium")).is_none());
        let (app, rel) = macos_app_bundle_parts(Path::new(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ))
        .unwrap();
        assert_eq!(app, PathBuf::from("/Applications/Google Chrome.app"));
        assert_eq!(rel, PathBuf::from("Contents/MacOS/Google Chrome"));

        let root = temp_dir("branded-bundle");
        let fake_app = root.join("Google Chrome.app");
        let fake_exe = fake_app.join("Contents/MacOS/Google Chrome");
        fs::create_dir_all(fake_exe.parent().unwrap()).unwrap();
        fs::write(&fake_exe, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::write(fake_app.join("Contents/Info.plist"), b"<plist/>").unwrap();

        let data_dir = root.join("data");
        let first = resolve_branded_browser_executable(BrowserEngine::Chrome, &fake_exe, &data_dir);
        assert_eq!(
            first,
            data_dir.join("runtime/CCDuo Chrome.app/Contents/MacOS/Google Chrome")
        );
        assert!(first.is_file());
        assert!(data_dir.join("runtime/.ccduo-chrome.stamp").is_file());
        assert!(data_dir.join("runtime/ccduo-browser.icns").is_file());

        // Second call hits cache and returns the exact same managed path
        let second = resolve_branded_browser_executable(BrowserEngine::Chrome, &fake_exe, &data_dir);
        assert_eq!(second, first);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn audits_timezone_language_webrtc_and_ipv6_dns_honestly() {
        use crate::model::{BrowserOs, CustomProxy, IpChecker, IpVersion, ProxyConfig, WindowExitCheck};

        let dir = temp_dir("env-audit");
        let profile = BrowserProfile {
            name: "audit-win".into(),
            os: BrowserOs::Macos,
            os_version: "host".into(),
            engine: BrowserEngine::Chrome,
            engine_version: "installed".into(),
            user_agent: String::new(),
            startup_urls: vec!["https://claude.ai/".into()],
            language: MatchMode::Ip,
            ui_language: MatchMode::Ip,
            timezone: MatchMode::Ip,
            geo_prompt: GeoPrompt::Block,
            geolocation: MatchMode::Ip,
            sound: true,
            disable_ipv6: true,
        };
        let proxy = ProxyConfig {
            mode: ProxyMode::Custom,
            custom: Some(CustomProxy {
                protocol: ProxyProtocol::Ss,
                host: "ss.example.com".into(),
                port: Some(8388),
                username: String::new(),
                password: "secret".into(),
                cipher: "aes-256-gcm".into(),
                ip_version: IpVersion::Ipv4,
                refresh_url: String::new(),
                checker: IpChecker::Ip2location,
            }),
            pool_proxy_id: None,
        };
        sync_chrome_preferences(&profile, Some("en-US,en"), &dir).unwrap();

        let mut win = BrowserWindow {
            id: "win-audit".into(),
            code: "ENV-01".into(),
            group: "默认分组".into(),
            account_id: None,
            profile_key: "win-audit".into(),
            proxy,
            profile,
            last_check: Some(WindowExitCheck {
                ok: true,
                exit_ip: Some("198.51.100.10".into()),
                exit_ipv6: None,
                ipv6_checked: true,
                country: Some("US".into()),
                region: Some("Hawaii".into()),
                city: Some("Honolulu".into()),
                timezone: Some("Pacific/Honolulu".into()),
                latency_ms: Some(55),
                message: "出口 IP 198.51.100.10 · US".into(),
                checked_at: 1000,
            }),
            created_at: 1,
            last_launched_at: None,
        };

        // 1. Healthy IPv4-only window -> all 3 audit items Pass
        let items = audit_window_environment(&win, &dir);
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|i| i.status == AuditStatus::Pass));
        assert!(items[0].summary.contains("Pacific/Honolulu"));
        assert!(items[0].summary.contains("en-US"));

        // 2. Exposed IPv6 exit -> ipv6_dns must Fail and report the exposed IPv6 address
        win.last_check.as_mut().unwrap().exit_ipv6 = Some("2001:db8::1".into());
        let leak_items = audit_window_environment(&win, &dir);
        let ipv6_item = leak_items.iter().find(|i| i.key == "ipv6_dns").unwrap();
        assert_eq!(ipv6_item.status, AuditStatus::Fail);
        assert!(ipv6_item.summary.contains("2001:db8::1"));

        // 3. Disabling IPv6 protection -> ipv6_dns Fail
        win.last_check.as_mut().unwrap().exit_ipv6 = None;
        win.profile.disable_ipv6 = false;
        let off_items = audit_window_environment(&win, &dir);
        assert_eq!(
            off_items.iter().find(|i| i.key == "ipv6_dns").unwrap().status,
            AuditStatus::Fail
        );

        // 4. Custom timezone -> timezone_language Warn
        win.profile.timezone = MatchMode::Custom;
        let custom_items = audit_window_environment(&win, &dir);
        assert_eq!(
            custom_items.iter().find(|i| i.key == "timezone_language").unwrap().status,
            AuditStatus::Warn
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
