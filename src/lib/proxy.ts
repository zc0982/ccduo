import type { CustomProxy, PoolProxy, ProxyConfig, ProxyProtocol } from "./types";
import { PROXY_MODE_LABEL, SS_CIPHERS } from "./defaults";

const ALLOWED_SS_CIPHER_SET: ReadonlySet<string> = new Set(SS_CIPHERS.map((c) => c.value));

export function isAllowedSsCipher(cipher: string | null | undefined): boolean {
  if (!cipher) return false;
  return ALLOWED_SS_CIPHER_SET.has(cipher.trim().toLowerCase());
}

function decodeBase64Bytes(input: string): Uint8Array | null {
  const cleaned = input.trim();
  if (!cleaned) return null;
  const standard = cleaned.replace(/-/g, "+").replace(/_/g, "/");
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(standard)) return null;
  const padLen = (4 - (standard.length % 4)) % 4;
  const padded = standard + "=".repeat(padLen);
  try {
    const bin = atob(padded);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) {
      bytes[i] = bin.charCodeAt(i);
    }
    return bytes;
  } catch {
    return null;
  }
}

function decodeBase64Utf8(input: string): string | null {
  const bytes = decodeBase64Bytes(input);
  if (!bytes) return null;
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

function safeDecodeUriComponentOnce(input: string): string | null {
  try {
    return decodeURIComponent(input);
  } catch {
    return null;
  }
}

/** Validates SS password/PSK rules (matching `shadowsocks-rust` 1.25.0). */
export function validateSsPassword(cipher: string | null | undefined, password: string): string | undefined {
  if (!password) return "请填写 SS 密码或密钥";
  const normalized = (cipher ?? "").trim().toLowerCase();
  if (!normalized.startsWith("2022-blake3-")) return undefined;

  const parts = password.split(":");
  if (normalized === "2022-blake3-chacha20-poly1305") {
    if (parts.length !== 1) {
      return "SS-2022 ChaCha20 仅支持单个 32 字节 Base64 密钥";
    }
    const bytes = decodeBase64Bytes(parts[0]);
    if (!bytes || bytes.length !== 32) {
      return "SS-2022 ChaCha20 密钥需为 32 字节 Base64";
    }
    return undefined;
  }

  const expectedLen = normalized === "2022-blake3-aes-128-gcm" ? 16 : 32;
  for (const part of parts) {
    const bytes = decodeBase64Bytes(part);
    if (!bytes || bytes.length !== expectedLen) {
      return `SS-2022 密钥格式无效：每段需为 ${expectedLen} 字节 Base64（多用户以 : 分隔）`;
    }
  }
  return undefined;
}

export type ProxyParseResult =
  | { ok: true; value: Partial<CustomProxy> }
  | { ok: false; error: string };

function parseHostPort(hostPart: string): { host: string; port: number; ipVersion?: "ipv6" } | null {
  const bracket = /^\[([^\]]+)\]:(\d+)$/.exec(hostPart);
  if (bracket) {
    const host = bracket[1].trim();
    const port = Number(bracket[2]);
    if (!isValidHost(host) || !isValidPort(port)) return null;
    return { host, port, ipVersion: "ipv6" };
  }
  const idx = hostPart.lastIndexOf(":");
  if (idx <= 0) return null;
  const host = hostPart.slice(0, idx).trim();
  const portRaw = hostPart.slice(idx + 1);
  if (!/^\d+$/.test(portRaw)) return null;
  const port = Number(portRaw);
  // Reject bare IPv6 without brackets
  if (host.includes(":")) return null;
  if (!isValidHost(host) || !isValidPort(port)) return null;
  return { host, port };
}

function parseSsUri(raw: string): ProxyParseResult {
  // Strip `ss://` prefix
  let body = raw.slice(5);
  // 1. Strip `#fragment` first
  const hashIdx = body.indexOf("#");
  if (hashIdx >= 0) {
    body = body.slice(0, hashIdx);
  }
  // 2. Split `?query` and explicitly reject SIP003 `plugin` parameter at any query position
  const queryIdx = body.indexOf("?");
  if (queryIdx >= 0) {
    const query = body.slice(queryIdx + 1);
    body = body.slice(0, queryIdx);
    const params = query.split("&").filter(Boolean);
    for (const pair of params) {
      const eq = pair.indexOf("=");
      const key = (eq >= 0 ? pair.slice(0, eq) : pair).trim().toLowerCase();
      if (key === "plugin") {
        return { ok: false, error: "暂不支持带 SIP003 插件（?plugin=...）的 SS 链接" };
      }
    }
  }

  body = body.replace(/\/+$/, "");
  if (!body) {
    return { ok: false, error: "SS 链接内容为空，请检查格式" };
  }

  let cipher = "";
  let password = "";
  let hostPart = "";

  const atIdx = body.lastIndexOf("@");
  if (atIdx >= 0) {
    // SIP002: ss://<userinfo>@<host>:<port>
    const userinfo = body.slice(0, atIdx);
    hostPart = body.slice(atIdx + 1);
    if (!userinfo || !hostPart) {
      return { ok: false, error: "SS 链接缺少认证信息或主机端口" };
    }
    if (userinfo.includes(":")) {
      // Plaintext userinfo (used by SS-2022 and plaintext SIP002)
      const colonIdx = userinfo.indexOf(":");
      const rawMethod = userinfo.slice(0, colonIdx);
      const rawPass = userinfo.slice(colonIdx + 1);
      const decMethod = safeDecodeUriComponentOnce(rawMethod);
      const decPass = safeDecodeUriComponentOnce(rawPass);
      if (decMethod === null || decPass === null) {
        return { ok: false, error: "SS 链接 URL 编码无效" };
      }
      cipher = decMethod.trim().toLowerCase();
      password = decPass;
    } else {
      // Base64 / Base64URL encoded `method:password`
      const decoded = decodeBase64Utf8(userinfo);
      if (!decoded || !decoded.includes(":")) {
        return { ok: false, error: "SS 链接 Base64 认证信息无法解析" };
      }
      const colonIdx = decoded.indexOf(":");
      cipher = decoded.slice(0, colonIdx).trim().toLowerCase();
      password = decoded.slice(colonIdx + 1);
      if (cipher.startsWith("2022-blake3-")) {
        return { ok: false, error: "SS-2022 链接不应使用 Base64 包装用户信息，请使用明文 method:key@host:port 格式" };
      }
    }
  } else {
    // Legacy: ss://BASE64(method:password@host:port)
    const decoded = decodeBase64Utf8(body);
    if (!decoded) {
      return { ok: false, error: "SS Legacy 链接 Base64 解码失败" };
    }
    const decodedAt = decoded.lastIndexOf("@");
    if (decodedAt < 0) {
      return { ok: false, error: "SS Legacy 链接缺少 @host:port" };
    }
    const userPart = decoded.slice(0, decodedAt);
    hostPart = decoded.slice(decodedAt + 1);
    const colonIdx = userPart.indexOf(":");
    if (colonIdx <= 0) {
      return { ok: false, error: "SS Legacy 链接缺少加密方式或密码" };
    }
    cipher = userPart.slice(0, colonIdx).trim().toLowerCase();
    password = userPart.slice(colonIdx + 1);
    if (cipher.startsWith("2022-blake3-")) {
      return { ok: false, error: "SS-2022 不支持 Legacy 整段 Base64 格式，请使用 SIP002 明文格式" };
    }
  }

  if (!isAllowedSsCipher(cipher)) {
    return { ok: false, error: `不支持的 SS 加密方式“${cipher || "空"}”（仅支持 AEAD 与 SS-2022）` };
  }
  const passError = validateSsPassword(cipher, password);
  if (passError) {
    return { ok: false, error: passError };
  }
  const hp = parseHostPort(hostPart);
  if (!hp) {
    return { ok: false, error: "SS 链接主机或端口格式无效" };
  }

  return {
    ok: true,
    value: {
      protocol: "ss",
      cipher,
      password,
      username: "",
      refreshUrl: "",
      host: hp.host,
      port: hp.port,
      ipVersion: hp.ipVersion ?? "ipv4",
    },
  };
}

/**
 * 智能识别（带明确失败原因）：
 *   ss://BASE64(method:password)@host:port#name (SIP002)
 *   ss://2022-blake3-aes-128-gcm:key@host:port#name (SS-2022)
 *   ss://BASE64(method:password@host:port)#name (Legacy)
 *   host:port
 *   host:port:username:password
 *   username:password@host:port
 *   socks5://username:password@host:port
 */
export function parseProxyStringDetailed(raw: string): ProxyParseResult {
  let text = raw.trim();
  if (!text) return { ok: false, error: "无法识别，请检查格式" };

  if (/^ss:\/\//i.test(text)) {
    return parseSsUri(text);
  }

  const result: Partial<CustomProxy> = {};
  const scheme = /^(socks5h?|https?):\/\//i.exec(text);
  if (scheme) {
    const s = scheme[1].toLowerCase();
    result.protocol = (s.startsWith("socks") ? "socks5" : s) as ProxyProtocol;
    text = text.slice(scheme[0].length);
  }
  text = text.replace(/\/+$/, "");

  let hostPart = text;
  const at = text.lastIndexOf("@");
  if (at >= 0) {
    const [username, ...password] = text.slice(0, at).split(":");
    result.username = username;
    result.password = password.join(":");
    hostPart = text.slice(at + 1);
  }

  // [ipv6]:port
  const bracket = /^\[([^\]]+)\]:(\d+)(?::(.*))?$/.exec(hostPart);
  if (bracket) {
    result.host = bracket[1];
    result.port = Number(bracket[2]);
    result.ipVersion = "ipv6";
    if (bracket[3] && at < 0) {
      const [u, ...p] = bracket[3].split(":");
      result.username = u;
      result.password = p.join(":");
    }
  } else {
    const parts = hostPart.split(":");
    if (parts.length < 2) return { ok: false, error: "无法识别，请检查格式" };
    result.host = parts[0];
    result.port = Number(parts[1]);
    if (parts.length >= 4 && at < 0) {
      result.username = parts[2];
      result.password = parts.slice(3).join(":");
    }
  }

  if (!result.host || !isValidHost(result.host) || !isValidPort(result.port)) {
    return { ok: false, error: "无法识别，请检查主机与端口格式" };
  }
  return { ok: true, value: result };
}

/** Convenience wrapper returning parsed fields or `null`. */
export function parseProxyString(raw: string): Partial<CustomProxy> | null {
  const res = parseProxyStringDetailed(raw);
  return res.ok ? res.value : null;
}

export function isValidPort(port: unknown): port is number {
  return typeof port === "number" && Number.isInteger(port) && port > 0 && port < 65536;
}

export function isValidHost(host: string): boolean {
  const h = host.trim();
  return h.length > 0 && !/\s/.test(h) && !h.includes("/");
}

export function isValidUrl(url: string): boolean {
  return /^https?:\/\/[^\s/$.?#].[^\s]*$/i.test(url.trim());
}

export function formatHostPort(host: string, port: number | null | undefined): string {
  const h = host.trim();
  const displayHost = h.includes(":") && !h.startsWith("[") ? `[${h}]` : h;
  return `${displayHost}:${port ?? ""}`;
}

export function formatProtocolBadge(protocol: ProxyProtocol, cipher?: string | null): string {
  if (protocol === "ss") {
    const c = cipher?.trim();
    return c ? `SS (${c})` : "SS";
  }
  return protocol.toUpperCase();
}

/** Label for the 账号列表「代理配置」column and the summary panel (always secret-free). */
export function proxyLabel(proxy: ProxyConfig | null, pool: readonly PoolProxy[]): string {
  if (!proxy) return "未选择";
  if (proxy.mode === "pool") {
    const found = pool.find((p) => p.id === proxy.poolProxyId);
    if (!found) return "已移除的代理";
    return found.protocol === "ss" ? `${found.name} · ${formatProtocolBadge("ss", found.cipher)}` : found.name;
  }
  if (proxy.mode === "custom" && proxy.custom) {
    const hp = formatHostPort(proxy.custom.host, proxy.custom.port);
    return proxy.custom.protocol === "ss" ? `${formatProtocolBadge("ss", proxy.custom.cipher)} · ${hp}` : hp;
  }
  return PROXY_MODE_LABEL[proxy.mode];
}
