import { describe, expect, it } from "vitest";
import { isValidUrl, parseProxyString, parseProxyStringDetailed, proxyLabel, validateSsPassword } from "../proxy";
import { nextWindowName } from "../defaults";

describe("parseProxyString (智能识别)", () => {
  it("parses host:port", () => {
    expect(parseProxyString("198.51.100.20:1080")).toEqual({ host: "198.51.100.20", port: 1080 });
  });

  it("parses host:port:username:password", () => {
    expect(parseProxyString("proxy.example.com:8000:alice:s3cret")).toEqual({
      host: "proxy.example.com",
      port: 8000,
      username: "alice",
      password: "s3cret",
    });
  });

  it("parses username:password@host:port", () => {
    expect(parseProxyString("alice:s3cret@10.0.0.2:3128")).toEqual({
      host: "10.0.0.2",
      port: 3128,
      username: "alice",
      password: "s3cret",
    });
  });

  it("reads the scheme and keeps colons inside passwords", () => {
    expect(parseProxyString("socks5://bob:a:b:c@h.example:1080/")).toEqual({
      protocol: "socks5",
      host: "h.example",
      port: 1080,
      username: "bob",
      password: "a:b:c",
    });
    expect(parseProxyString("socks5h://h:1")?.protocol).toBe("socks5");
    expect(parseProxyString("http://h:80")?.protocol).toBe("http");
  });

  it("parses bracketed IPv6", () => {
    expect(parseProxyString("[2001:db8::1]:1080")).toEqual({ host: "2001:db8::1", port: 1080, ipVersion: "ipv6" });
  });

  it("rejects incomplete or out-of-range input", () => {
    expect(parseProxyString("")).toBeNull();
    expect(parseProxyString("just-a-host")).toBeNull();
    expect(parseProxyString("h:0")).toBeNull();
    expect(parseProxyString("h:70000")).toBeNull();
    expect(parseProxyString("h:port")).toBeNull();
  });

  it("parses SIP002, SS-2022, Legacy, UTF-8, and IPv6 ss:// URIs", () => {
    // SIP002 Base64URL without padding + fragment
    const b64url = btoa("aes-256-gcm:my:sec@ret").replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
    expect(parseProxyString(`ss://${b64url}@jp.example.com:8388#Tokyo`)).toEqual({
      protocol: "ss",
      cipher: "aes-256-gcm",
      password: "my:sec@ret",
      username: "",
      refreshUrl: "",
      host: "jp.example.com",
      port: 8388,
      ipVersion: "ipv4",
    });

    // SIP002 plaintext userinfo with percent-encoded special chars (+ / = :) and UTF-8
    expect(parseProxyString("ss://chacha20-ietf-poly1305:p%2B%2F%3D%3A%E5%AF%86@198.51.100.8:443/#node")).toEqual({
      protocol: "ss",
      cipher: "chacha20-ietf-poly1305",
      password: "p+/=:密",
      username: "",
      refreshUrl: "",
      host: "198.51.100.8",
      port: 443,
      ipVersion: "ipv4",
    });

    // SS-2022 AES-128 multi-user identity chain + IPv6
    const psk16A = "AAAAAAAAAAAAAAAAAAAAAA==";
    const psk16B = "AQEBAQEBAQEBAQEBAQEBAQ==";
    expect(
      parseProxyString(`ss://2022-blake3-aes-128-gcm:${encodeURIComponent(`${psk16A}:${psk16B}`)}@[2001:db8::1]:9443#v6`),
    ).toEqual({
      protocol: "ss",
      cipher: "2022-blake3-aes-128-gcm",
      password: `${psk16A}:${psk16B}`,
      username: "",
      refreshUrl: "",
      host: "2001:db8::1",
      port: 9443,
      ipVersion: "ipv6",
    });

    // Legacy standard Base64 containing '/' and '@' in password
    const legacy = btoa("aes-128-gcm:p@ss/word@sg.example.com:10443");
    expect(parseProxyString(`ss://${legacy}#Legacy`)).toEqual({
      protocol: "ss",
      cipher: "aes-128-gcm",
      password: "p@ss/word",
      username: "",
      refreshUrl: "",
      host: "sg.example.com",
      port: 10443,
      ipVersion: "ipv4",
    });
  });

  it("rejects SIP003 plugins, legacy stream ciphers, and malformed SS-2022 keys with clear reasons", () => {
    const b64 = btoa("aes-256-gcm:pass");
    const withPlugin = parseProxyStringDetailed(`ss://${b64}@h.example:8388/?foo=1&plugin=obfs-local%3Bobfs%3Dhttp#p`);
    expect(withPlugin.ok).toBe(false);
    if (!withPlugin.ok) expect(withPlugin.error).toContain("SIP003");

    const weakCipher = parseProxyStringDetailed(`ss://${btoa("rc4-md5:pass")}@h.example:8388`);
    expect(weakCipher.ok).toBe(false);
    if (!weakCipher.ok) expect(weakCipher.error).toContain("rc4-md5");

    // SS-2022 must not wrap userinfo in base64
    const psk16 = "AAAAAAAAAAAAAAAAAAAAAA==";
    const b64Ss2022 = parseProxyStringDetailed(`ss://${btoa(`2022-blake3-aes-128-gcm:${psk16}`)}@h.example:8388`);
    expect(b64Ss2022.ok).toBe(false);

    // SS-2022 ChaCha20 rejects multi-user identity chain
    const psk32 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    expect(validateSsPassword("2022-blake3-chacha20-poly1305", psk32)).toBeUndefined();
    expect(validateSsPassword("2022-blake3-chacha20-poly1305", `${psk32}:${psk32}`)).toBeDefined();
  });
});

describe("isValidUrl", () => {
  it("accepts http(s) only", () => {
    expect(isValidUrl("https://claude.ai/")).toBe(true);
    expect(isValidUrl("http://localhost:3000")).toBe(true);
    expect(isValidUrl("claude.ai")).toBe(false);
    expect(isValidUrl("ftp://x.y")).toBe(false);
  });
});

describe("proxyLabel", () => {
  const pool = [{ id: "p1", name: "旅居网络", country: "US", countryName: "United States", protocol: "socks5" as const, host: "h", port: 1 }];
  it("labels each mode for the account table", () => {
    expect(proxyLabel(null, pool)).toBe("未选择");
    expect(proxyLabel({ mode: "system", custom: null, poolProxyId: null }, pool)).toBe("跟随系统");
    expect(proxyLabel({ mode: "pool", custom: null, poolProxyId: "p1" }, pool)).toBe("旅居网络");
    expect(proxyLabel({ mode: "pool", custom: null, poolProxyId: "gone" }, pool)).toBe("已移除的代理");
    expect(
      proxyLabel(
        {
          mode: "custom",
          custom: {
            protocol: "ss",
            host: "2001:db8::1",
            port: 8388,
            username: "",
            password: "secret",
            cipher: "aes-256-gcm",
            ipVersion: "ipv6",
            refreshUrl: "",
            checker: "ipinfo",
          },
          poolProxyId: null,
        },
        pool,
      ),
    ).toBe("SS (aes-256-gcm) · [2001:db8::1]:8388");
  });
});

describe("nextWindowName", () => {
  const day = new Date(2026, 9, 28);
  it("uses the date and the first free suffix", () => {
    expect(nextWindowName([], day)).toBe("20261028-01");
    expect(nextWindowName(["20261028-01", "20261028-02"], day)).toBe("20261028-03");
  });
});
