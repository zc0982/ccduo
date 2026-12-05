//! Proxy resolution, connectivity checks and dynamic-IP refresh.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::model::{
    ConnectionResult, IpChecker, IpVersion, PoolProxy, ProxyConfig, ProxyMode, ProxyProtocol,
    WindowExitCheck,
};
use crate::ss_bridge::{self, SsNodeSpec};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
const IPV6_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// A concrete upstream proxy, after looking up pool entries (or after bridging SS locally).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProxy {
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub cipher: String,
    pub ip_version: IpVersion,
    /// True when this instance represents a local loopback mixed SOCKS5 + HTTP CONNECT bridge
    /// fronting a Shadowsocks upstream node.
    pub is_ss_bridge: bool,
}

impl ResolvedProxy {
    /// Creates a local loopback proxy pointing at CCDuo's embedded mixed SOCKS5/HTTP SS bridge.
    pub fn local_ss_bridge(port: u16) -> Self {
        Self {
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".into(),
            port,
            username: String::new(),
            password: String::new(),
            cipher: String::new(),
            ip_version: IpVersion::Ipv4,
            is_ss_bridge: true,
        }
    }

    fn host_port(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// Returns `Ok(Some(SsNodeSpec))` if this proxy is a Shadowsocks node.
    pub fn ss_spec(&self) -> Result<Option<SsNodeSpec>, String> {
        if self.protocol != ProxyProtocol::Ss {
            return Ok(None);
        }
        SsNodeSpec::new(
            &self.host,
            self.port,
            &self.cipher,
            &self.password,
            self.ip_version == IpVersion::Ipv4,
        )
        .map(Some)
    }

    /// Canonical proxy fingerprint (includes full credentials/identity chain, never logged).
    pub fn fingerprint(&self) -> String {
        format!(
            "{:?}|{:?}|{}|{}|{}|{}|{}",
            self.protocol,
            self.ip_version,
            self.host.trim().to_ascii_lowercase(),
            self.port,
            self.cipher.trim().to_ascii_lowercase(),
            self.username,
            self.password
        )
    }

    /// Secret-free display label suitable for UI status cards.
    pub fn display_label(&self) -> String {
        if self.protocol == ProxyProtocol::Ss {
            let cipher = if self.cipher.trim().is_empty() {
                "SS"
            } else {
                self.cipher.trim()
            };
            format!("SS ({cipher}) · {}", self.host_port())
        } else {
            let proto = match self.protocol {
                ProxyProtocol::Socks5 => "SOCKS5",
                ProxyProtocol::Http => "HTTP",
                ProxyProtocol::Https => "HTTPS",
                ProxyProtocol::Ss => "SS",
            };
            format!("{proto} · {}", self.host_port())
        }
    }

    /// `scheme://host:port` for Chrome's `--proxy-server`.
    pub fn chrome_arg(&self) -> String {
        let scheme = match self.protocol {
            ProxyProtocol::Socks5 | ProxyProtocol::Ss => "socks5",
            ProxyProtocol::Http => "http",
            ProxyProtocol::Https => "https",
        };
        format!("{scheme}://{}", self.host_port())
    }

    /// URL for `ureq 2.12` (note: `ureq` accepts `socks5://` and forwards target hostnames for remote DNS;
    /// `socks5h://` is rejected by `ureq`).
    fn ureq_url(&self) -> String {
        // ureq tunnels HTTPS through HTTP CONNECT, so both HTTP flavours use `http://`.
        let scheme = match self.protocol {
            ProxyProtocol::Socks5 | ProxyProtocol::Ss => "socks5",
            ProxyProtocol::Http | ProxyProtocol::Https => "http",
        };
        if self.username.is_empty() {
            format!("{scheme}://{}", self.host_port())
        } else {
            format!("{scheme}://{}:{}@{}", self.username, self.password, self.host_port())
        }
    }

    /// Formats a proxy URL suitable for `HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY`.
    /// - For CCDuo's local SS bridge, returns `http://127.0.0.1:<port>` (HTTP CONNECT via `local-http`)
    ///   because Claude Code CLI does not support SOCKS proxy environment variables.
    /// - For direct SOCKS5 proxies, uses `socks5h://` so DNS resolution stays on the proxy side.
    pub fn env_url(&self) -> String {
        if self.is_ss_bridge {
            return format!("http://{}", self.host_port());
        }
        let scheme = match self.protocol {
            ProxyProtocol::Socks5 | ProxyProtocol::Ss => "socks5h",
            ProxyProtocol::Http => "http",
            ProxyProtocol::Https => "https",
        };
        if self.username.is_empty() {
            format!("{scheme}://{}", self.host_port())
        } else {
            format!(
                "{scheme}://{}:{}@{}",
                percent_encode_userinfo(&self.username),
                percent_encode_userinfo(&self.password),
                self.host_port()
            )
        }
    }
}

fn percent_encode_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if unreserved {
            out.push(*byte as char);
        } else {
            out.push('%');
            out.push(hex_upper(byte >> 4));
            out.push(hex_upper(byte & 0x0f));
        }
    }
    out
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        _ => (b'A' + (nibble - 10)) as char,
    }
}

/// `Ok(None)` means "use the system network".
pub fn resolve(proxy: Option<&ProxyConfig>, pool: &[PoolProxy]) -> Result<Option<ResolvedProxy>, String> {
    let Some(proxy) = proxy else { return Ok(None) };
    match proxy.mode {
        ProxyMode::System => Ok(None),
        ProxyMode::Custom => {
            let c = proxy.custom.as_ref().ok_or("缺少代理配置")?;
            let port = c.port.filter(|p| *p > 0).ok_or("代理端口无效")?;
            let host = c.host.trim();
            if host.is_empty() {
                return Err("请填写代理主机".into());
            }
            if c.protocol == ProxyProtocol::Ss {
                let ipv4_only = c.ip_version == IpVersion::Ipv4;
                let spec = ss_bridge::validate_ss_fields(host, Some(port), &c.cipher, &c.password, ipv4_only)?;
                return Ok(Some(ResolvedProxy {
                    protocol: ProxyProtocol::Ss,
                    host: spec.host,
                    port: spec.port,
                    username: String::new(),
                    password: spec.password,
                    cipher: spec.cipher,
                    ip_version: c.ip_version,
                    is_ss_bridge: false,
                }));
            }
            Ok(Some(ResolvedProxy {
                protocol: c.protocol,
                host: host.to_string(),
                port,
                username: c.username.clone(),
                password: c.password.clone(),
                cipher: String::new(),
                ip_version: c.ip_version,
                is_ss_bridge: false,
            }))
        }
        ProxyMode::Pool => {
            let id = proxy.pool_proxy_id.as_deref().ok_or("请选择代理")?;
            let p = pool.iter().find(|p| p.id == id).ok_or("所选代理不在代理池中")?;
            let ip_version = if p.host.contains(':') { IpVersion::Ipv6 } else { IpVersion::Ipv4 };
            if p.protocol == ProxyProtocol::Ss {
                let spec = ss_bridge::validate_ss_fields(
                    &p.host,
                    Some(p.port),
                    &p.cipher,
                    &p.password,
                    ip_version == IpVersion::Ipv4,
                )?;
                return Ok(Some(ResolvedProxy {
                    protocol: ProxyProtocol::Ss,
                    host: spec.host,
                    port: spec.port,
                    username: String::new(),
                    password: spec.password,
                    cipher: spec.cipher,
                    ip_version,
                    is_ss_bridge: false,
                }));
            }
            Ok(Some(ResolvedProxy {
                protocol: p.protocol,
                host: p.host.clone(),
                port: p.port,
                username: p.username.clone(),
                password: p.password.clone(),
                cipher: String::new(),
                ip_version,
                is_ss_bridge: false,
            }))
        }
    }
}

pub fn checker_for(proxy: &ProxyConfig) -> IpChecker {
    proxy.custom.as_ref().map(|c| c.checker).unwrap_or(IpChecker::Ipinfo)
}

pub fn failure(message: impl Into<String>) -> ConnectionResult {
    ConnectionResult {
        ok: false,
        latency_ms: None,
        exit_ip: None,
        exit_ipv6: None,
        ipv6_checked: false,
        country: None,
        region: None,
        city: None,
        timezone: None,
        message: message.into(),
        local_socks5_url: None,
    }
}

fn tcp_reachable(host: &str, port: u16, ipv4_only: bool) -> Result<(), String> {
    let all_addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|_| format!("无法解析主机 {host}"))?
        .collect();
    let addrs: Vec<_> = if ipv4_only {
        all_addrs.into_iter().filter(|a| a.is_ipv4()).collect()
    } else {
        all_addrs
    };
    if addrs.is_empty() {
        return Err(if ipv4_only {
            format!("主机 {host} 无可用的 IPv4 地址（已禁用 IPv6）")
        } else {
            "无可用地址".into()
        });
    }
    let mut last = String::from("无可用地址");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => last = "连接超时".into(),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => last = "端口拒绝连接".into(),
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

fn agent_with_timeout(proxy: Option<&ResolvedProxy>, timeout: Duration) -> Result<ureq::Agent, String> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(concat!("CCDuo/", env!("CARGO_PKG_VERSION")));
    if let Some(p) = proxy {
        let upstream = ureq::Proxy::new(p.ureq_url()).map_err(|_| "代理地址无效".to_string())?;
        builder = builder.proxy(upstream);
    }
    Ok(builder.build())
}

fn agent(proxy: Option<&ResolvedProxy>) -> Result<ureq::Agent, String> {
    agent_with_timeout(proxy, REQUEST_TIMEOUT)
}

/// Probes an IPv6-only endpoint through the exact same proxy channel to detect whether
/// IPv6 egress is exposed. Returns `Some(ipv6)` only when a valid IPv6 address is observed.
fn probe_ipv6_exit(proxy: Option<&ResolvedProxy>, existing_exit_ip: Option<&str>) -> Option<String> {
    if let Some(ip) = existing_exit_ip {
        if ip.parse::<std::net::Ipv6Addr>().is_ok() {
            return Some(ip.to_string());
        }
    }
    let client = agent_with_timeout(proxy, IPV6_PROBE_TIMEOUT).ok()?;
    let resp = client.get("https://api6.ipify.org?format=json").call().ok()?;
    let body = resp.into_string().ok()?;
    let json: serde_json::Value = serde_json::from_str(&body).ok()?;
    let ip = json_str(&json, "ip")?;
    ip.parse::<std::net::Ipv6Addr>().ok().map(|_| ip)
}

fn describe(err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(t) => {
            let text = t.to_string();
            if text.contains("timed out") { "请求超时".into() } else { text }
        }
    }
}

/// Maps an ISO-3166-1 alpha-2 country code to `(primary_locale, accept_languages)`.
pub fn locale_for_country(country: &str) -> (&'static str, &'static str) {
    match country.trim().to_ascii_uppercase().as_str() {
        "US" => ("en-US", "en-US,en"),
        "GB" | "UK" => ("en-GB", "en-GB,en"),
        "CA" => ("en-CA", "en-CA,en"),
        "AU" => ("en-AU", "en-AU,en"),
        "NZ" => ("en-NZ", "en-NZ,en"),
        "IE" => ("en-IE", "en-IE,en"),
        "SG" => ("en-SG", "en-SG,en"),
        "IN" => ("en-IN", "en-IN,en"),
        "PH" => ("en-PH", "en-PH,en"),
        "MY" => ("en-MY", "en-MY,en"),
        "JP" => ("ja-JP", "ja-JP,ja,en-US,en"),
        "KR" => ("ko-KR", "ko-KR,ko,en-US,en"),
        "DE" => ("de-DE", "de-DE,de,en-US,en"),
        "AT" => ("de-AT", "de-AT,de,en-US,en"),
        "CH" => ("de-CH", "de-CH,de,en-US,en"),
        "FR" => ("fr-FR", "fr-FR,fr,en-US,en"),
        "NL" => ("nl-NL", "nl-NL,nl,en-US,en"),
        "BE" => ("nl-BE", "nl-BE,nl,fr-BE,en-US,en"),
        "ES" => ("es-ES", "es-ES,es,en-US,en"),
        "IT" => ("it-IT", "it-IT,it,en-US,en"),
        "PT" => ("pt-PT", "pt-PT,pt,en-US,en"),
        "BR" => ("pt-BR", "pt-BR,pt,en-US,en"),
        "SE" => ("sv-SE", "sv-SE,sv,en-US,en"),
        "NO" => ("nb-NO", "nb-NO,nb,en-US,en"),
        "DK" => ("da-DK", "da-DK,da,en-US,en"),
        "FI" => ("fi-FI", "fi-FI,fi,en-US,en"),
        "PL" => ("pl-PL", "pl-PL,pl,en-US,en"),
        "CZ" => ("cs-CZ", "cs-CZ,cs,en-US,en"),
        "TR" => ("tr-TR", "tr-TR,tr,en-US,en"),
        "TH" => ("th-TH", "th-TH,th,en-US,en"),
        "VN" => ("vi-VN", "vi-VN,vi,en-US,en"),
        "ID" => ("id-ID", "id-ID,id,en-US,en"),
        "TW" => ("zh-TW", "zh-TW,zh,en-US,en"),
        "HK" => ("zh-HK", "zh-HK,zh,en-US,en"),
        "MO" => ("zh-MO", "zh-MO,zh,en-US,en"),
        "CN" => ("zh-CN", "zh-CN,zh,en-US,en"),
        _ => ("en-US", "en-US,en"),
    }
}

/// Resolves a canonical IANA timezone name (e.g. `Pacific/Honolulu`) from checker output.
/// Handles providers like IP2Location that return a numeric UTC offset (`-10:00`) instead of an IANA zone.
pub fn resolve_iana_timezone(
    country: Option<&str>,
    region: Option<&str>,
    city: Option<&str>,
    raw_tz: Option<&str>,
) -> Option<String> {
    if let Some(tz) = raw_tz.map(str::trim).filter(|s| !s.is_empty()) {
        if crate::browser::is_valid_iana_timezone(tz) {
            return Some(tz.to_string());
        }
    }

    let cc = country.map(|s| s.trim().to_ascii_uppercase()).unwrap_or_default();
    let reg = region.map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let cty = city.map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let off = raw_tz.map(str::trim).unwrap_or_default();

    let mapped: Option<&'static str> = match cc.as_str() {
        "US" => {
            if reg.contains("hawaii") || cty.contains("honolulu") || off == "-10:00" {
                Some("Pacific/Honolulu")
            } else if reg.contains("alaska") || cty.contains("anchorage") || off == "-09:00" {
                Some("America/Anchorage")
            } else if reg.contains("arizona") || cty.contains("phoenix") {
                Some("America/Phoenix")
            } else if reg.contains("california")
                || reg.contains("washington")
                || reg.contains("oregon")
                || reg.contains("nevada")
                || cty.contains("los angeles")
                || cty.contains("san jose")
                || cty.contains("san francisco")
                || cty.contains("seattle")
                || off == "-08:00"
            {
                Some("America/Los_Angeles")
            } else if reg.contains("colorado")
                || reg.contains("utah")
                || reg.contains("montana")
                || reg.contains("wyoming")
                || reg.contains("new mexico")
                || reg.contains("idaho")
                || cty.contains("denver")
                || cty.contains("salt lake")
                || off == "-07:00"
            {
                Some("America/Denver")
            } else if reg.contains("texas")
                || reg.contains("illinois")
                || reg.contains("minnesota")
                || reg.contains("missouri")
                || reg.contains("wisconsin")
                || reg.contains("iowa")
                || reg.contains("kansas")
                || reg.contains("oklahoma")
                || reg.contains("louisiana")
                || reg.contains("alabama")
                || reg.contains("tennessee")
                || cty.contains("chicago")
                || cty.contains("dallas")
                || cty.contains("houston")
                || off == "-06:00"
            {
                Some("America/Chicago")
            } else {
                Some("America/New_York")
            }
        }
        "CA" => {
            if reg.contains("british columbia") || cty.contains("vancouver") || off == "-08:00" {
                Some("America/Vancouver")
            } else if reg.contains("alberta") || cty.contains("calgary") || off == "-07:00" {
                Some("America/Edmonton")
            } else if reg.contains("nova scotia") || cty.contains("halifax") || off == "-04:00" {
                Some("America/Halifax")
            } else {
                Some("America/Toronto")
            }
        }
        "AU" => {
            if reg.contains("western") || cty.contains("perth") || off == "+08:00" {
                Some("Australia/Perth")
            } else if reg.contains("south australia") || cty.contains("adelaide") || off == "+09:30" {
                Some("Australia/Adelaide")
            } else if reg.contains("queensland") || cty.contains("brisbane") {
                Some("Australia/Brisbane")
            } else if reg.contains("victoria") || cty.contains("melbourne") {
                Some("Australia/Melbourne")
            } else {
                Some("Australia/Sydney")
            }
        }
        "JP" => Some("Asia/Tokyo"),
        "SG" => Some("Asia/Singapore"),
        "HK" => Some("Asia/Hong_Kong"),
        "TW" => Some("Asia/Taipei"),
        "MO" => Some("Asia/Macau"),
        "KR" => Some("Asia/Seoul"),
        "CN" => Some("Asia/Shanghai"),
        "GB" | "UK" => Some("Europe/London"),
        "IE" => Some("Europe/Dublin"),
        "DE" => Some("Europe/Berlin"),
        "FR" => Some("Europe/Paris"),
        "NL" => Some("Europe/Amsterdam"),
        "BE" => Some("Europe/Brussels"),
        "CH" => Some("Europe/Zurich"),
        "AT" => Some("Europe/Vienna"),
        "IT" => Some("Europe/Rome"),
        "ES" => Some("Europe/Madrid"),
        "PT" => Some("Europe/Lisbon"),
        "SE" => Some("Europe/Stockholm"),
        "NO" => Some("Europe/Oslo"),
        "DK" => Some("Europe/Copenhagen"),
        "FI" => Some("Europe/Helsinki"),
        "PL" => Some("Europe/Warsaw"),
        "CZ" => Some("Europe/Prague"),
        "TR" => Some("Europe/Istanbul"),
        "IN" => Some("Asia/Kolkata"),
        "TH" => Some("Asia/Bangkok"),
        "VN" => Some("Asia/Ho_Chi_Minh"),
        "MY" => Some("Asia/Kuala_Lumpur"),
        "PH" => Some("Asia/Manila"),
        "ID" => Some("Asia/Jakarta"),
        "NZ" => Some("Pacific/Auckland"),
        "AE" => Some("Asia/Dubai"),
        "IL" => Some("Asia/Jerusalem"),
        "ZA" => Some("Africa/Johannesburg"),
        "BR" => Some("America/Sao_Paulo"),
        "AR" => Some("America/Argentina/Buenos_Aires"),
        "CL" => Some("America/Santiago"),
        "CO" => Some("America/Bogota"),
        "MX" => Some("America/Mexico_City"),
        "RU" => Some("Europe/Moscow"),
        _ => None,
    };

    mapped.map(str::to_string)
}

/// Checks reachability and exit IP using an already-prepared `ResolvedProxy` (including any
/// active local SS bridge endpoint). Also verifies upstream TCP reachability when `upstream_probe`
/// is supplied (e.g. the real SS server host:port).
pub fn test_resolved(
    effective_proxy: Option<&ResolvedProxy>,
    upstream_probe: Option<(&str, u16, bool)>,
    checker: IpChecker,
    persistent_socks5_url: Option<String>,
) -> ConnectionResult {
    let started = Instant::now();
    if let Some((host, port, ipv4_only)) = upstream_probe {
        if let Err(e) = tcp_reachable(host, port, ipv4_only) {
            return failure(e);
        }
    } else if let Some(p) = effective_proxy {
        if let Err(e) = tcp_reachable(&p.host, p.port, p.ip_version == IpVersion::Ipv4) {
            return failure(e);
        }
    }

    let url = match checker {
        IpChecker::Ipinfo => "https://ipinfo.io/json",
        IpChecker::Ipapi => "http://ip-api.com/json/?fields=status,message,query,countryCode,regionName,city,timezone",
        IpChecker::Ip2location => "https://api.ip2location.io/",
    };
    let client = match agent(effective_proxy) {
        Ok(a) => a,
        Err(e) => return failure(e),
    };
    let body = match client.get(url).call() {
        Ok(resp) => resp.into_string().unwrap_or_default(),
        Err(e) => {
            return failure(if effective_proxy.is_some() {
                format!("代理可连接，但请求失败：{}", describe(e))
            } else {
                describe(e)
            })
        }
    };
    let latency = started.elapsed().as_millis() as u64;
    let mut result = parse_check_response(checker, &body, latency);
    if result.ok {
        // If provider (e.g. IP2Location) returned only an offset that could not be mapped locally,
        // try a lightweight fallback lookup on ip-api through the same proxy to get the exact IANA zone.
        let needs_iana = result
            .timezone
            .as_deref()
            .is_none_or(|tz| !crate::browser::is_valid_iana_timezone(tz));
        if needs_iana && !matches!(checker, IpChecker::Ipapi) {
            if let Ok(resp) = client
                .get("http://ip-api.com/json/?fields=status,timezone,countryCode")
                .call()
            {
                if let Ok(fb_body) = resp.into_string() {
                    if let Ok(fb_json) = serde_json::from_str::<serde_json::Value>(&fb_body) {
                        if let Some(tz) = json_str(&fb_json, "timezone")
                            .filter(|t| crate::browser::is_valid_iana_timezone(t))
                        {
                            result.timezone = Some(tz);
                        }
                        if result.country.is_none() {
                            result.country = json_str(&fb_json, "countryCode");
                        }
                    }
                }
            }
        }
        result.exit_ipv6 = probe_ipv6_exit(effective_proxy, result.exit_ip.as_deref());
        result.ipv6_checked = true;
        result.local_socks5_url = persistent_socks5_url;
    }
    result
}

fn json_str(json: &serde_json::Value, key: &str) -> Option<String> {
    json.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) fn parse_check_response(checker: IpChecker, body: &str, latency: u64) -> ConnectionResult {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else {
        return failure("出口检测服务返回无效响应");
    };
    if matches!(checker, IpChecker::Ipapi) && json_str(&json, "status").as_deref() == Some("fail") {
        let detail = json_str(&json, "message").unwrap_or_else(|| "出口检测服务返回失败".into());
        return failure(detail);
    }

    let (ip_key, country_key, region_key, city_key, tz_key) = match checker {
        IpChecker::Ipinfo => ("ip", "country", "region", "city", "timezone"),
        IpChecker::Ipapi => ("query", "countryCode", "regionName", "city", "timezone"),
        IpChecker::Ip2location => ("ip", "country_code", "region_name", "city_name", "time_zone"),
    };

    let exit_ip = json_str(&json, ip_key).filter(|ip| ip.parse::<std::net::IpAddr>().is_ok());
    let Some(ip) = exit_ip else {
        return failure("出口检测服务未返回有效出口 IP");
    };
    let country = json_str(&json, country_key);
    let region = json_str(&json, region_key);
    let city = json_str(&json, city_key);
    let raw_timezone = json_str(&json, tz_key);
    let timezone = resolve_iana_timezone(
        country.as_deref(),
        region.as_deref(),
        city.as_deref(),
        raw_timezone.as_deref(),
    )
    .or(raw_timezone);
    let message = match &country {
        Some(c) => format!("出口 IP {ip} · {c}"),
        None => format!("出口 IP {ip}"),
    };
    ConnectionResult {
        ok: true,
        latency_ms: Some(latency),
        exit_ip: Some(ip),
        exit_ipv6: None,
        ipv6_checked: false,
        country,
        region,
        city,
        timezone,
        message,
        local_socks5_url: None,
    }
}

pub fn to_exit_check(result: &ConnectionResult, checked_at: u64) -> WindowExitCheck {
    WindowExitCheck {
        ok: result.ok,
        exit_ip: result.exit_ip.clone(),
        exit_ipv6: result.exit_ipv6.clone(),
        ipv6_checked: result.ipv6_checked,
        country: result.country.clone(),
        region: result.region.clone(),
        city: result.city.clone(),
        timezone: result.timezone.clone(),
        latency_ms: result.latency_ms,
        message: result.message.clone(),
        checked_at,
    }
}

/// Calls a dynamic proxy provider's refresh URL (direct, not through the proxy).
pub fn refresh_ip(url: &str) -> Result<String, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("刷新 URL 需以 http:// 或 https:// 开头".into());
    }
    match agent(None)?.get(url).call() {
        Ok(resp) => Ok(format!("已请求刷新 · HTTP {}", resp.status())),
        Err(e) => Err(format!("刷新失败 · {}", describe(e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_url_uses_socks5h_and_encodes_userinfo() {
        let proxy = ResolvedProxy {
            protocol: ProxyProtocol::Socks5,
            host: "proxy.example.com".into(),
            port: 1080,
            username: "user@one".into(),
            password: "p:w/d%?# ".into(),
            cipher: String::new(),
            ip_version: IpVersion::Ipv4,
            is_ss_bridge: false,
        };
        assert_eq!(
            proxy.env_url(),
            "socks5h://user%40one:p%3Aw%2Fd%25%3F%23%20@proxy.example.com:1080"
        );
    }

    #[test]
    fn env_url_uses_http_for_local_ss_bridge_and_handles_ipv6() {
        let bridged = ResolvedProxy::local_ss_bridge(51234);
        assert_eq!(bridged.chrome_arg(), "socks5://127.0.0.1:51234");
        assert_eq!(bridged.env_url(), "http://127.0.0.1:51234");

        let proxy = ResolvedProxy {
            protocol: ProxyProtocol::Https,
            host: "2001:db8::1".into(),
            port: 8443,
            username: String::new(),
            password: String::new(),
            cipher: String::new(),
            ip_version: IpVersion::Ipv6,
            is_ss_bridge: false,
        };
        assert_eq!(proxy.env_url(), "https://[2001:db8::1]:8443");
    }

    #[test]
    fn parse_check_response_extracts_geo_and_rejects_empty_or_invalid_ip() {
        let info = parse_check_response(
            IpChecker::Ipinfo,
            r#"{"ip":"192.0.2.15","country":"US","region":"California","city":"Los Angeles","timezone":"America/Los_Angeles"}"#,
            118,
        );
        assert!(info.ok);
        assert_eq!(info.exit_ip.as_deref(), Some("192.0.2.15"));
        assert_eq!(info.country.as_deref(), Some("US"));
        assert_eq!(info.region.as_deref(), Some("California"));
        assert_eq!(info.city.as_deref(), Some("Los Angeles"));
        assert_eq!(info.timezone.as_deref(), Some("America/Los_Angeles"));
        assert_eq!(info.latency_ms, Some(118));

        let api = parse_check_response(
            IpChecker::Ipapi,
            r#"{"status":"success","query":"198.51.100.42","countryCode":"JP","regionName":"Tokyo","city":"Tokyo","timezone":"Asia/Tokyo"}"#,
            95,
        );
        assert!(api.ok);
        assert_eq!(api.exit_ip.as_deref(), Some("198.51.100.42"));
        assert_eq!(api.country.as_deref(), Some("JP"));
        assert_eq!(api.region.as_deref(), Some("Tokyo"));
        assert_eq!(api.timezone.as_deref(), Some("Asia/Tokyo"));

        let api_fail = parse_check_response(
            IpChecker::Ipapi,
            r#"{"status":"fail","message":"reserved range"}"#,
            30,
        );
        assert!(!api_fail.ok);
        assert_eq!(api_fail.message, "reserved range");

        let ip2 = parse_check_response(
            IpChecker::Ip2location,
            r#"{"ip":"203.0.113.9","country_code":"SG","region_name":"Central Singapore","city_name":"Singapore","time_zone":"+08:00"}"#,
            72,
        );
        assert!(ip2.ok);
        assert_eq!(ip2.country.as_deref(), Some("SG"));
        assert_eq!(ip2.region.as_deref(), Some("Central Singapore"));
        assert_eq!(ip2.city.as_deref(), Some("Singapore"));
        assert_eq!(ip2.timezone.as_deref(), Some("Asia/Singapore"));

        let ip2_hawaii = parse_check_response(
            IpChecker::Ip2location,
            r#"{"ip":"72.253.143.165","country_code":"US","region_name":"Hawaii","city_name":"Honolulu","time_zone":"-10:00"}"#,
            120,
        );
        assert!(ip2_hawaii.ok);
        assert_eq!(ip2_hawaii.timezone.as_deref(), Some("Pacific/Honolulu"));
        assert_eq!(locale_for_country("US"), ("en-US", "en-US,en"));
        assert_eq!(locale_for_country("JP"), ("ja-JP", "ja-JP,ja,en-US,en"));

        // Invalid / empty responses must never falsely pass
        assert!(!parse_check_response(IpChecker::Ipinfo, "", 10).ok);
        assert!(!parse_check_response(IpChecker::Ipinfo, "<html>not json</html>", 10).ok);
        assert!(!parse_check_response(IpChecker::Ipinfo, r#"{"country":"US"}"#, 10).ok);
        assert!(!parse_check_response(IpChecker::Ipinfo, r#"{"ip":"not-an-ip"}"#, 10).ok);

        let exit_check = to_exit_check(&info, 1700000000);
        assert!(exit_check.ok);
        assert_eq!(exit_check.checked_at, 1700000000);
        assert_eq!(exit_check.timezone.as_deref(), Some("America/Los_Angeles"));
    }
}
