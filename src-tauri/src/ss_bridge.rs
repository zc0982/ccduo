//! Embedded Shadowsocks -> local SOCKS5 + HTTP CONNECT bridge (`127.0.0.1:<port>`).
//!
//! Uses `shadowsocks-service` with `local` + `local-http` so a single loopback TCP listener
//! serves both SOCKS5 (Chrome, Firefox, `ureq`) and HTTP CONNECT (Claude Code CLI) over the
//! same Shadowsocks upstream tunnel.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use shadowsocks::config::{Mode, ServerAddr, ServerConfig};
use shadowsocks::crypto::CipherKind;
use shadowsocks_service::config::{
    Config, ConfigType, LocalConfig, LocalInstanceConfig, ProtocolType, ServerInstanceConfig,
};
use shadowsocks_service::local::Server as LocalServer;
use tokio::sync::{oneshot, Mutex, Notify};
use tokio::task::JoinHandle;

/// Strict allowlist of modern AEAD & Shadowsocks-2022 ciphers.
pub const ALLOWED_SS_CIPHERS: &[&str] = &[
    "aes-128-gcm",
    "aes-256-gcm",
    "chacha20-ietf-poly1305",
    "2022-blake3-aes-128-gcm",
    "2022-blake3-aes-256-gcm",
    "2022-blake3-chacha20-poly1305",
];

/// Canonical identity of a Shadowsocks upstream node.
/// Uses the full raw password (including complete SS-2022 identity chain and ordering)
/// so nodes sharing the same server key suffix never share a bridge port.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SsNodeSpec {
    pub host: String,
    pub port: u16,
    pub cipher: String,
    pub password: String,
    pub ipv4_only: bool,
}

impl SsNodeSpec {
    pub fn new(host: &str, port: u16, cipher: &str, password: &str, ipv4_only: bool) -> Result<Self, String> {
        let host = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
        let cipher = cipher.trim().to_ascii_lowercase();
        let spec = Self {
            host,
            port,
            cipher,
            password: password.to_string(),
            ipv4_only,
        };
        let _ = spec.to_server_config()?;
        Ok(spec)
    }

    /// Validates all parameters against the allowlist and `shadowsocks::ServerConfig::new`.
    /// Never includes the secret password in returned error strings.
    pub fn to_server_config(&self) -> Result<ServerConfig, String> {
        if self.host.is_empty() {
            return Err("请填写 SS 服务器地址".into());
        }
        if self.port == 0 {
            return Err("SS 代理端口无效".into());
        }
        if self.cipher.is_empty() {
            return Err("请选择 SS 加密方式".into());
        }
        if !is_allowed_ss_cipher(&self.cipher) {
            return Err(format!("不支持的 SS 加密方式“{}”", self.cipher));
        }
        if self.password.is_empty() {
            return Err("请填写 SS 密码或密钥".into());
        }

        let kind = self
            .cipher
            .parse::<CipherKind>()
            .map_err(|_| format!("不支持的 SS 加密方式“{}”", self.cipher))?;

        let addr = match self.host.parse::<IpAddr>() {
            Ok(IpAddr::V6(_)) if self.ipv4_only => {
                return Err("当前代理已禁用 IPv6（IPv4 模式），如需连接 IPv6 节点请将代理 IP 类型切换为 IPv6".into());
            }
            Ok(ip) => ServerAddr::SocketAddr(SocketAddr::new(ip, self.port)),
            Err(_) => ServerAddr::DomainName(self.host.clone(), self.port),
        };

        ServerConfig::new(addr, self.password.clone(), kind).map_err(|err| {
            let text = err.to_string().to_ascii_lowercase();
            if self.cipher.starts_with("2022-blake3-") {
                if self.cipher == "2022-blake3-chacha20-poly1305" {
                    "SS-2022 ChaCha20 密钥格式无效：需为单个 32 字节 Base64 密钥".into()
                } else if self.cipher == "2022-blake3-aes-128-gcm" {
                    "SS-2022 AES-128 密钥格式无效：每段密钥需为 16 字节 Base64（多用户以 : 分隔）".into()
                } else {
                    "SS-2022 AES-256 密钥格式无效：每段密钥需为 32 字节 Base64（多用户以 : 分隔）".into()
                }
            } else if text.contains("key") || text.contains("password") || text.contains("base64") {
                "SS 密码或密钥格式无效".into()
            } else {
                "SS 节点配置无效，请检查主机、加密方式与密码".into()
            }
        })
    }

    #[allow(dead_code)]
    pub fn display_label(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!("SS ({}) · {host}:{}", self.cipher, self.port)
    }
}

impl fmt::Debug for SsNodeSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SsNodeSpec")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("cipher", &self.cipher)
            .field("ipv4_only", &self.ipv4_only)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

pub fn is_allowed_ss_cipher(cipher: &str) -> bool {
    let lower = cipher.trim().to_ascii_lowercase();
    ALLOWED_SS_CIPHERS.contains(&lower.as_str())
}

pub fn validate_ss_fields(
    host: &str,
    port: Option<u16>,
    cipher: &str,
    password: &str,
    ipv4_only: bool,
) -> Result<SsNodeSpec, String> {
    let port = port.filter(|p| *p > 0).ok_or_else(|| "代理端口无效".to_string())?;
    SsNodeSpec::new(host, port, cipher, password, ipv4_only)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeEndpoint {
    pub port: u16,
    pub socks5_url: String,
    pub http_url: String,
    /// True when backed by a persistent bridge (window or CLI pinned) rather than a short-lived test.
    pub persistent: bool,
}

impl BridgeEndpoint {
    pub fn from_port(port: u16, persistent: bool) -> Self {
        Self {
            port,
            socks5_url: format!("socks5://127.0.0.1:{port}"),
            http_url: format!("http://127.0.0.1:{port}"),
            persistent,
        }
    }
}

struct BridgeEntry {
    port: u16,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
    alive: Arc<AtomicBool>,
    pinned_cli: bool,
    window_refs: HashSet<String>,
    ephemeral_leases: usize,
}

impl BridgeEntry {
    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst) && !self.task.is_finished()
    }

    fn is_persistent(&self) -> bool {
        self.pinned_cli || !self.window_refs.is_empty()
    }

    fn has_any_ref(&self) -> bool {
        self.pinned_cli || !self.window_refs.is_empty() || self.ephemeral_leases > 0
    }

    fn stop(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        self.task.abort();
        self.alive.store(false, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct ManagerInner {
    entries: HashMap<SsNodeSpec, BridgeEntry>,
    in_flight: HashMap<SsNodeSpec, Arc<Notify>>,
}

/// Manages local `127.0.0.1:<port>` mixed SOCKS5 + HTTP CONNECT listeners backed by Shadowsocks.
#[derive(Default)]
pub struct SsBridgeManager {
    inner: Mutex<ManagerInner>,
}

/// RAII lease for temporary checks (`test_connection`, `check_window`).
/// Drops cleanly without leaking ports or background accept loops.
pub struct EphemeralBridgeLease {
    manager: Arc<SsBridgeManager>,
    spec: SsNodeSpec,
    endpoint: BridgeEndpoint,
    released: bool,
}

impl EphemeralBridgeLease {
    pub fn endpoint(&self) -> &BridgeEndpoint {
        &self.endpoint
    }

    pub async fn release(mut self) {
        self.released = true;
        self.manager.release_ephemeral(&self.spec).await;
    }
}

impl Drop for EphemeralBridgeLease {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let manager = Arc::clone(&self.manager);
        let spec = self.spec.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                manager.release_ephemeral(&spec).await;
            });
        }
    }
}

async fn start_local_server(spec: &SsNodeSpec) -> Result<BridgeEntry, String> {
    let server_cfg = spec.to_server_config()?;

    let mut config = Config::new(ConfigType::Local);
    config.ipv6_first = false;
    if spec.ipv4_only {
        // Strictly disable IPv6 outbound dialing at the socket layer (`UseIPv4`).
        config.outbound_bind_addr = Some(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    }
    config.server.push(ServerInstanceConfig::with_server_config(server_cfg));
    // Hard invariant: never launch local SOCKS with an empty server list (which bypasses directly).
    if config.server.len() != 1 {
        return Err("SS 上游节点配置异常".into());
    }

    let mut local = LocalConfig::new(ProtocolType::Socks);
    local.addr = Some(ServerAddr::SocketAddr(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        0,
    )));
    local.mode = Mode::TcpOnly;
    config.local.push(LocalInstanceConfig::with_local_config(local));

    let server = LocalServer::new(config)
        .await
        .map_err(|e| format!("无法启动本地 SS 桥接监听：{e}"))?;

    let local_addr = server
        .socks_servers()
        .first()
        .and_then(|s| s.tcp_server())
        .ok_or_else(|| "本地 SS 桥接未初始化 TCP 监听".to_string())?
        .local_addr()
        .map_err(|e| format!("无法读取本地 SS 桥接端口：{e}"))?;

    let port = local_addr.port();
    if port == 0 {
        return Err("本地 SS 桥接端口分配失败".into());
    }

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let alive = Arc::new(AtomicBool::new(true));
    let alive_flag = Arc::clone(&alive);

    let task = tokio::spawn(async move {
        tokio::select! {
            _ = server.run() => {}
            _ = shutdown_rx => {}
        }
        alive_flag.store(false, Ordering::SeqCst);
    });

    Ok(BridgeEntry {
        port,
        shutdown_tx: Some(shutdown_tx),
        task,
        alive,
        pinned_cli: false,
        window_refs: HashSet::new(),
        ephemeral_leases: 0,
    })
}

impl SsBridgeManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Singleflight helper: ensures an alive entry exists for `spec`, then runs `mutate` under lock.
    async fn ensure_and_mutate<R>(
        &self,
        spec: &SsNodeSpec,
        mutate: impl FnOnce(&mut BridgeEntry) -> R,
    ) -> Result<R, String> {
        // Validate upfront before touching shared maps.
        let _ = spec.to_server_config()?;

        loop {
            let wait_notify = {
                let mut guard = self.inner.lock().await;
                if let Some(entry) = guard.entries.get_mut(spec) {
                    if entry.is_alive() {
                        return Ok(mutate(entry));
                    }
                    if let Some(dead) = guard.entries.remove(spec) {
                        dead.stop();
                    }
                }
                if let Some(notify) = guard.in_flight.get(spec) {
                    Some(Arc::clone(notify))
                } else {
                    guard.in_flight.insert(spec.clone(), Arc::new(Notify::new()));
                    None
                }
            };

            if let Some(notify) = wait_notify {
                notify.notified().await;
                continue;
            }

            // We own the singleflight slot for `spec`.
            let started = start_local_server(spec).await;

            let mut guard = self.inner.lock().await;
            let notify = guard.in_flight.remove(spec);
            let result = match started {
                Ok(mut entry) => {
                    let out = mutate(&mut entry);
                    guard.entries.insert(spec.clone(), entry);
                    Ok(out)
                }
                Err(err) => Err(err),
            };
            drop(guard);

            if let Some(n) = notify {
                n.notify_waiters();
            }
            return result;
        }
    }

    /// Borrows an existing persistent bridge or starts a temporary one for connection checks.
    pub async fn acquire_ephemeral(
        self: &Arc<Self>,
        spec: &SsNodeSpec,
    ) -> Result<EphemeralBridgeLease, String> {
        let endpoint = self
            .ensure_and_mutate(spec, |entry| {
                entry.ephemeral_leases += 1;
                BridgeEndpoint::from_port(entry.port, entry.is_persistent())
            })
            .await?;

        Ok(EphemeralBridgeLease {
            manager: Arc::clone(self),
            spec: spec.clone(),
            endpoint,
            released: false,
        })
    }

    async fn release_ephemeral(&self, spec: &SsNodeSpec) {
        let mut guard = self.inner.lock().await;
        let should_remove = if let Some(entry) = guard.entries.get_mut(spec) {
            entry.ephemeral_leases = entry.ephemeral_leases.saturating_sub(1);
            !entry.has_any_ref()
        } else {
            false
        };
        if should_remove {
            if let Some(entry) = guard.entries.remove(spec) {
                entry.stop();
            }
        }
    }

    /// Acquires (or reuses) a persistent bridge for a running browser window identified by `profile_key`.
    /// Automatically detaches `profile_key` from any previously bound bridge and reclaims it if unused.
    pub async fn acquire_for_window(
        &self,
        profile_key: &str,
        spec: &SsNodeSpec,
    ) -> Result<BridgeEndpoint, String> {
        let key = profile_key.to_string();
        let endpoint = self
            .ensure_and_mutate(spec, |entry| {
                entry.window_refs.insert(key.clone());
                BridgeEndpoint::from_port(entry.port, true)
            })
            .await?;

        let mut guard = self.inner.lock().await;
        let stale: Vec<SsNodeSpec> = guard
            .entries
            .iter_mut()
            .filter_map(|(other_spec, entry)| {
                if other_spec != spec && entry.window_refs.remove(&key) && !entry.has_any_ref() {
                    Some(other_spec.clone())
                } else {
                    None
                }
            })
            .collect();
        for s in stale {
            if let Some(entry) = guard.entries.remove(&s) {
                entry.stop();
            }
        }
        Ok(endpoint)
    }

    /// Releases a window's reference when the browser exits or stops.
    /// Does NOT stop bridges pinned by CLI commands (retained for the CCDuo session).
    pub async fn release_window(&self, profile_key: &str) {
        let mut guard = self.inner.lock().await;
        let stale: Vec<SsNodeSpec> = guard
            .entries
            .iter_mut()
            .filter_map(|(spec, entry)| {
                if entry.window_refs.remove(profile_key) && !entry.has_any_ref() {
                    Some(spec.clone())
                } else {
                    None
                }
            })
            .collect();
        for s in stale {
            if let Some(entry) = guard.entries.remove(&s) {
                entry.stop();
            }
        }
    }

    /// Acquires (or reuses) a bridge for a Claude CLI command and pins it until CCDuo exits.
    pub async fn acquire_for_cli(&self, spec: &SsNodeSpec) -> Result<BridgeEndpoint, String> {
        self.ensure_and_mutate(spec, |entry| {
            entry.pinned_cli = true;
            BridgeEndpoint::from_port(entry.port, true)
        })
        .await
    }

    /// Looks up a currently alive **persistent** bridge for `spec` (never returns ephemeral-only ports).
    pub async fn lookup_persistent(&self, spec: &SsNodeSpec) -> Option<BridgeEndpoint> {
        let mut guard = self.inner.lock().await;
        if let Some(entry) = guard.entries.get(spec) {
            if entry.is_alive() && entry.is_persistent() {
                return Some(BridgeEndpoint::from_port(entry.port, true));
            }
            if !entry.is_alive() {
                if let Some(dead) = guard.entries.remove(spec) {
                    dead.stop();
                }
            }
        }
        None
    }

    /// Looks up the active bridge currently held by a running window `profile_key`.
    #[allow(dead_code)]
    pub async fn lookup_for_window(&self, profile_key: &str) -> Option<(SsNodeSpec, BridgeEndpoint)> {
        let mut guard = self.inner.lock().await;
        let mut dead_keys = Vec::new();
        let mut found = None;

        for (spec, entry) in &guard.entries {
            if !entry.is_alive() {
                dead_keys.push(spec.clone());
                continue;
            }
            if entry.window_refs.contains(profile_key) {
                found = Some((spec.clone(), BridgeEndpoint::from_port(entry.port, true)));
                break;
            }
        }
        for k in dead_keys {
            if let Some(dead) = guard.entries.remove(&k) {
                dead.stop();
            }
        }
        found
    }

    /// Stops all active local bridges on application shutdown.
    pub async fn shutdown_all(&self) {
        let mut guard = self.inner.lock().await;
        let entries: Vec<BridgeEntry> = guard.entries.drain().map(|(_, e)| e).collect();
        drop(guard);
        for entry in entries {
            entry.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const PSK_16_A: &str = "AAAAAAAAAAAAAAAAAAAAAA==";
    const PSK_16_B: &str = "AQEBAQEBAQEBAQEBAQEBAQ==";
    const PSK_32_A: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    const PSK_32_B: &str = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";

    #[test]
    fn validates_allowed_ciphers_and_ss2022_key_rules() {
        for cipher in ["aes-128-gcm", "aes-256-gcm", "chacha20-ietf-poly1305"] {
            assert!(SsNodeSpec::new("example.com", 8388, cipher, "secret-pass", true).is_ok());
        }

        // IPv6 host literal is blocked in IPv4-only mode, allowed when ipv4_only = false
        assert!(SsNodeSpec::new("2001:db8::1", 8388, "aes-256-gcm", "secret", true).is_err());
        assert!(SsNodeSpec::new("2001:db8::1", 8388, "aes-256-gcm", "secret", false).is_ok());

        // SS-2022 AES-128: 16B PSK and multi-user identity chain
        assert!(SsNodeSpec::new("127.0.0.1", 8388, "2022-blake3-aes-128-gcm", PSK_16_A, true).is_ok());
        assert!(SsNodeSpec::new(
            "127.0.0.1",
            8388,
            "2022-blake3-aes-128-gcm",
            &format!("{PSK_16_A}:{PSK_16_B}"),
            true
        )
        .is_ok());
        assert!(SsNodeSpec::new("127.0.0.1", 8388, "2022-blake3-aes-128-gcm", "not-base64", true).is_err());

        // SS-2022 AES-256: 32B PSK and multi-user identity chain
        assert!(SsNodeSpec::new("127.0.0.1", 8388, "2022-blake3-aes-256-gcm", PSK_32_A, true).is_ok());
        assert!(SsNodeSpec::new(
            "127.0.0.1",
            8388,
            "2022-blake3-aes-256-gcm",
            &format!("{PSK_32_A}:{PSK_32_B}"),
            true
        )
        .is_ok());
        assert!(SsNodeSpec::new("127.0.0.1", 8388, "2022-blake3-aes-256-gcm", PSK_16_A, true).is_err());

        // SS-2022 ChaCha20: single 32B PSK only (multi-user chain rejected)
        assert!(SsNodeSpec::new("127.0.0.1", 8388, "2022-blake3-chacha20-poly1305", PSK_32_A, true).is_ok());
        assert!(SsNodeSpec::new(
            "127.0.0.1",
            8388,
            "2022-blake3-chacha20-poly1305",
            &format!("{PSK_32_A}:{PSK_32_B}"),
            true
        )
        .is_err());

        // Legacy stream ciphers rejected
        assert!(SsNodeSpec::new("127.0.0.1", 8388, "rc4-md5", "pass", true).is_err());
        assert!(SsNodeSpec::new("127.0.0.1", 8388, "aes-256-cfb", "pass", true).is_err());

        // Errors and Debug output must never leak password
        let secret = "SuperSecret_Pass_999";
        let err = SsNodeSpec::new("127.0.0.1", 8388, "2022-blake3-aes-256-gcm", secret, true).unwrap_err();
        assert!(!err.contains(secret));
        let valid = SsNodeSpec::new("127.0.0.1", 8388, "aes-256-gcm", secret, true).unwrap();
        assert!(!format!("{valid:?}").contains(secret));
    }

    #[test]
    fn identity_chain_order_keeps_distinct_fingerprints() {
        let a = SsNodeSpec::new(
            "127.0.0.1",
            8388,
            "2022-blake3-aes-128-gcm",
            &format!("{PSK_16_A}:{PSK_16_B}"),
            true,
        )
        .unwrap();
        let b = SsNodeSpec::new(
            "127.0.0.1",
            8388,
            "2022-blake3-aes-128-gcm",
            &format!("{PSK_16_B}:{PSK_16_A}"),
            true,
        )
        .unwrap();
        assert_ne!(a, b);
    }

    async fn spawn_echo_http_server(hits: Arc<AtomicUsize>) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let hits = Arc::clone(&hits);
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = sock.read(&mut buf).await;
                    hits.fetch_add(1, Ordering::SeqCst);
                    let body = r#"{"ip":"198.51.100.77","country":"JP","region":"Tokyo","city":"Tokyo","timezone":"Asia/Tokyo"}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        (port, handle)
    }

    async fn spawn_local_ss_server(
        cipher: &str,
        password: &str,
    ) -> (
        u16,
        Arc<shadowsocks_service::net::FlowStat>,
        oneshot::Sender<()>,
        JoinHandle<()>,
    ) {
        let kind: CipherKind = cipher.parse().unwrap();
        let addr = ServerAddr::SocketAddr(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
        let server_cfg = ServerConfig::new(addr, password.to_string(), kind).unwrap();

        let builder = shadowsocks_service::server::ServerBuilder::new(server_cfg);
        let flow_stat = builder.flow_stat();
        let server = builder.build().await.unwrap();
        let bound_port = server
            .tcp_server()
            .unwrap()
            .local_addr()
            .unwrap()
            .port();

        let (tx, rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            tokio::select! {
                _ = server.run() => {}
                _ = rx => {}
            }
        });
        (bound_port, flow_stat, tx, handle)
    }

    #[tokio::test]
    async fn offline_end_to_end_all_six_ciphers_socks5_and_http_plus_negative_cases() {
        let hits = Arc::new(AtomicUsize::new(0));
        let (echo_port, echo_task) = spawn_echo_http_server(Arc::clone(&hits)).await;
        let manager = Arc::new(SsBridgeManager::new());

        let cases: &[(&str, &str)] = &[
            ("aes-128-gcm", "pass-128"),
            ("aes-256-gcm", "pass-256"),
            ("chacha20-ietf-poly1305", "pass-chacha"),
            ("2022-blake3-aes-128-gcm", PSK_16_A),
            ("2022-blake3-aes-256-gcm", PSK_32_A),
            ("2022-blake3-chacha20-poly1305", PSK_32_A),
        ];

        for (cipher, password) in cases {
            let (ss_port, flow_stat, ss_stop, ss_task) = spawn_local_ss_server(cipher, password).await;
            let spec = SsNodeSpec::new("127.0.0.1", ss_port, cipher, password, true).unwrap();

            let lease = manager.acquire_ephemeral(&spec).await.unwrap();
            let ep = lease.endpoint().clone();
            assert!(!ep.persistent);

            // 1. Test SOCKS5 inbound (used by Chrome/Firefox/ureq)
            let before_socks = hits.load(Ordering::SeqCst);
            let before_tx = flow_stat.tx();
            let before_rx = flow_stat.rx();
            let socks_url = ep.socks5_url.clone();
            let target_url = format!("http://127.0.0.1:{echo_port}/check");
            let body_socks = tokio::task::spawn_blocking(move || {
                let agent = ureq::AgentBuilder::new()
                    .proxy(ureq::Proxy::new(socks_url).unwrap())
                    .timeout(std::time::Duration::from_secs(5))
                    .build();
                agent.get(&target_url).call().unwrap().into_string().unwrap()
            })
            .await
            .unwrap();
            assert!(body_socks.contains("198.51.100.77"), "SOCKS5 failed for {cipher}");
            assert_eq!(hits.load(Ordering::SeqCst), before_socks + 1);
            assert!(flow_stat.tx() > before_tx && flow_stat.rx() > before_rx, "SS server must observe SOCKS5 traffic for {cipher}");

            // 2. Test HTTP inbound on the EXACT SAME port (used by Claude Code CLI)
            let before_http = hits.load(Ordering::SeqCst);
            let before_tx2 = flow_stat.tx();
            let before_rx2 = flow_stat.rx();
            let http_url = ep.http_url.clone();
            let target_url2 = format!("http://127.0.0.1:{echo_port}/cli");
            let body_http = tokio::task::spawn_blocking(move || {
                let agent = ureq::AgentBuilder::new()
                    .proxy(ureq::Proxy::new(http_url).unwrap())
                    .timeout(std::time::Duration::from_secs(5))
                    .build();
                agent.get(&target_url2).call().unwrap().into_string().unwrap()
            })
            .await
            .unwrap();
            assert!(body_http.contains("198.51.100.77"), "HTTP proxy failed for {cipher}");
            assert_eq!(hits.load(Ordering::SeqCst), before_http + 1);
            assert!(flow_stat.tx() > before_tx2 && flow_stat.rx() > before_rx2, "SS server must observe HTTP traffic for {cipher}");

            // Releasing ephemeral lease stops the temporary listener cleanly.
            lease.release().await;
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
            assert!(
                tokio::net::TcpStream::connect(("127.0.0.1", ep.port)).await.is_err(),
                "ephemeral listener still open for {cipher}"
            );

            let _ = ss_stop.send(());
            ss_task.abort();
        }

        // Negative case 1: wrong password fails instead of bypassing directly
        let (ss_port, _flow_stat, ss_stop, ss_task) = spawn_local_ss_server("aes-256-gcm", "correct-secret").await;
        let wrong_spec = SsNodeSpec::new("127.0.0.1", ss_port, "aes-256-gcm", "wrong-secret", true).unwrap();
        let lease = manager.acquire_ephemeral(&wrong_spec).await.unwrap();
        let socks_url = lease.endpoint().socks5_url.clone();
        let target_url = format!("http://127.0.0.1:{echo_port}/wrong");
        let before_wrong = hits.load(Ordering::SeqCst);
        let res = tokio::task::spawn_blocking(move || {
            let agent = ureq::AgentBuilder::new()
                .proxy(ureq::Proxy::new(socks_url).unwrap())
                .timeout(std::time::Duration::from_secs(3))
                .build();
            agent.get(&target_url).call()
        })
        .await
        .unwrap();
        assert!(res.is_err(), "wrong password must not succeed");
        assert_eq!(hits.load(Ordering::SeqCst), before_wrong);
        lease.release().await;

        // Negative case 2: stopped SS server fails cleanly
        let _ = ss_stop.send(());
        ss_task.abort();
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        let stopped_spec = SsNodeSpec::new("127.0.0.1", ss_port, "aes-256-gcm", "correct-secret", true).unwrap();
        let lease2 = manager.acquire_ephemeral(&stopped_spec).await.unwrap();
        let socks_url2 = lease2.endpoint().socks5_url.clone();
        let target_url3 = format!("http://127.0.0.1:{echo_port}/stopped");
        let res2 = tokio::task::spawn_blocking(move || {
            let agent = ureq::AgentBuilder::new()
                .proxy(ureq::Proxy::new(socks_url2).unwrap())
                .timeout(std::time::Duration::from_secs(3))
                .build();
            agent.get(&target_url3).call()
        })
        .await
        .unwrap();
        assert!(res2.is_err(), "stopped SS server must not succeed");
        lease2.release().await;

        echo_task.abort();
    }

    #[tokio::test]
    async fn bridge_reuse_window_release_and_cli_pinning() {
        let manager = Arc::new(SsBridgeManager::new());
        let spec_a = SsNodeSpec::new("127.0.0.1", 19001, "aes-256-gcm", "pass-a", true).unwrap();
        let spec_b = SsNodeSpec::new("127.0.0.1", 19002, "aes-256-gcm", "pass-b", true).unwrap();

        // Two windows + CLI share node A -> same port
        let w1 = manager.acquire_for_window("win-1", &spec_a).await.unwrap();
        let w2 = manager.acquire_for_window("win-2", &spec_a).await.unwrap();
        let cli_a = manager.acquire_for_cli(&spec_a).await.unwrap();
        assert_eq!(w1.port, w2.port);
        assert_eq!(w1.port, cli_a.port);

        // Moving win-1 to node B gives a distinct port, while A stays alive for win-2 + CLI
        let w1_b = manager.acquire_for_window("win-1", &spec_b).await.unwrap();
        assert_ne!(w1_b.port, w1.port);

        // Stopping win-2 leaves node A alive because it was pinned by CLI!
        manager.release_window("win-2").await;
        assert_eq!(
            manager.lookup_persistent(&spec_a).await.map(|e| e.port),
            Some(cli_a.port)
        );

        // Stopping win-1 reclaims node B because it was NOT pinned by CLI
        manager.release_window("win-1").await;
        assert!(manager.lookup_persistent(&spec_b).await.is_none());

        manager.shutdown_all().await;
        assert!(manager.lookup_persistent(&spec_a).await.is_none());
    }
}
