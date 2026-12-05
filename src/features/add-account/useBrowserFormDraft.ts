import { useCallback, useEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { api, errorMessage } from "@/lib/api";
import { DEFAULT_SS_CIPHER, defaultBrowserProfile, emptyCustomProxy } from "@/lib/defaults";
import {
  isAllowedSsCipher,
  isValidHost,
  isValidPort,
  isValidUrl,
  parseProxyStringDetailed,
  validateSsPassword,
} from "@/lib/proxy";
import type { BrowserProfile, ConnectionResult, CustomProxy, PoolProxy, ProxyConfig, ProxyMode } from "@/lib/types";

export interface ProxyDraft {
  mode: ProxyMode;
  custom: CustomProxy;
  poolProxyId: string;
  /** 智能识别 raw text. */
  paste: string;
}

export type TestState = { status: "idle" } | { status: "testing" } | { status: "done"; result: ConnectionResult };

export type WindowErrors = Partial<
  Record<"name" | "host" | "port" | "cipher" | "password" | "refreshUrl" | "pool" | "startupUrls" | "paste", string>
>;

export interface RefreshState {
  busy: boolean;
  message: string | null;
  ok: boolean;
}

export interface BrowserFormFlow {
  proxies: readonly PoolProxy[];
  proxy: ProxyDraft;
  setProxy: Dispatch<SetStateAction<ProxyDraft>>;
  updateCustom: (patch: Partial<CustomProxy>) => void;
  applyPaste: (text: string) => void;
  browser: BrowserProfile;
  setBrowser: Dispatch<SetStateAction<BrowserProfile>>;
  startupUrlsText: string;
  setStartupUrlsText: Dispatch<SetStateAction<string>>;
  errors: WindowErrors;
  test: TestState;
  runTest: () => Promise<void>;
  refresh: RefreshState;
  refreshIp: () => Promise<void>;
}

export function normalizeCustomProxyForConfig(custom: CustomProxy): CustomProxy {
  if (custom.protocol === "ss") {
    return {
      ...custom,
      host: custom.host.trim(),
      username: "",
      cipher: (custom.cipher || DEFAULT_SS_CIPHER).trim().toLowerCase(),
      refreshUrl: "",
    };
  }
  return {
    ...custom,
    host: custom.host.trim(),
    username: custom.username.trim(),
    cipher: "",
    refreshUrl: custom.refreshUrl.trim(),
  };
}

export function toProxyConfig(draft: ProxyDraft): ProxyConfig {
  switch (draft.mode) {
    case "custom":
      return {
        mode: "custom",
        custom: normalizeCustomProxyForConfig(draft.custom),
        poolProxyId: null,
      };
    case "pool":
      return { mode: "pool", custom: null, poolProxyId: draft.poolProxyId || null };
    default:
      return { mode: "system", custom: null, poolProxyId: null };
  }
}

export function parseUrls(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
}

export function proxyDraftFromConfig(config: ProxyConfig | null | undefined, fallbackPoolId = ""): ProxyDraft {
  if (!config) {
    return { mode: "system", custom: emptyCustomProxy(), poolProxyId: fallbackPoolId, paste: "" };
  }
  return {
    mode: config.mode,
    custom: config.custom
      ? {
          ...emptyCustomProxy(),
          ...config.custom,
          cipher: config.custom.protocol === "ss" ? (config.custom.cipher || DEFAULT_SS_CIPHER) : "",
        }
      : emptyCustomProxy(),
    poolProxyId: config.poolProxyId ?? fallbackPoolId,
    paste: "",
  };
}

export function useBrowserFormDraft({
  initialName,
  takenNames,
  proxies,
}: {
  initialName: string;
  takenNames: readonly string[];
  proxies: readonly PoolProxy[];
}) {
  const [proxy, setProxy] = useState<ProxyDraft>(() => ({
    mode: "system",
    custom: emptyCustomProxy(),
    poolProxyId: "",
    paste: "",
  }));
  const [browser, setBrowser] = useState<BrowserProfile>(() => defaultBrowserProfile(initialName));
  const [startupUrlsText, setStartupUrlsText] = useState("https://claude.ai/");
  const [showErrors, setShowErrors] = useState(false);
  const [test, setTest] = useState<TestState>({ status: "idle" });
  const [refresh, setRefresh] = useState<RefreshState>({ busy: false, message: null, ok: true });
  const testSeqRef = useRef(0);
  const latestProxyKeyRef = useRef("");

  // Pick the first pool proxy once the list is known.
  useEffect(() => {
    if (!proxy.poolProxyId && proxies.length) {
      setProxy((p) => ({ ...p, poolProxyId: proxies[0].id }));
    }
  }, [proxies, proxy.poolProxyId]);

  // A test result only describes the proxy it was run against.
  const proxyKey = JSON.stringify(toProxyConfig(proxy));
  latestProxyKeyRef.current = proxyKey;
  useEffect(() => {
    testSeqRef.current += 1;
    setTest({ status: "idle" });
  }, [proxyKey]);

  const errors = useMemo<WindowErrors>(() => {
    const e: WindowErrors = {};
    const name = browser.name.trim();
    if (!name) e.name = "请填写浏览器名称";
    else if ([...name].length > 40) e.name = "浏览器名称不能超过 40 个字符";
    else if (takenNames.some((taken) => taken.trim() === name)) e.name = `浏览器窗口“${name}”已存在`;

    if (proxy.mode === "custom") {
      if (!isValidHost(proxy.custom.host)) e.host = "请填写代理主机";
      if (!isValidPort(proxy.custom.port)) e.port = "端口应为 1–65535";
      if (proxy.custom.protocol === "ss") {
        if (!isAllowedSsCipher(proxy.custom.cipher)) {
          e.cipher = "请选择支持的 SS 加密方式";
        }
        const passErr = validateSsPassword(proxy.custom.cipher, proxy.custom.password);
        if (passErr) e.password = passErr;
      } else if (proxy.custom.refreshUrl.trim() && !isValidUrl(proxy.custom.refreshUrl)) {
        e.refreshUrl = "刷新 URL 需以 http:// 或 https:// 开头";
      }
      if (proxy.paste.trim()) {
        const parsed = parseProxyStringDetailed(proxy.paste);
        if (!parsed.ok) e.paste = parsed.error;
      }
    }
    if (proxy.mode === "pool" && !proxies.some((p) => p.id === proxy.poolProxyId)) {
      e.pool = proxies.length ? "请选择代理" : "代理池为空，可切换至“添加代理IP”";
    }
    const urls = parseUrls(startupUrlsText);
    if (!urls.length) e.startupUrls = "至少填写一个启动网页";
    else if (urls.some((u) => !isValidUrl(u))) e.startupUrls = "每行一个 URL，需以 http:// 或 https:// 开头";
    return e;
  }, [browser.name, proxy, proxies, startupUrlsText, takenNames]);

  const visibleErrors = showErrors ? errors : {};
  const hasProxyError = Boolean(
    errors.host || errors.port || errors.cipher || errors.password || errors.paste || errors.pool,
  );

  const updateCustom = useCallback((patch: Partial<CustomProxy>) => {
    setProxy((p) => {
      const prevProto = p.custom.protocol;
      const nextProto = patch.protocol ?? prevProto;
      let nextCustom: CustomProxy = { ...p.custom, ...patch };
      // Isolate credentials and incompatible fields when switching between SS and regular proxies.
      if (prevProto !== nextProto) {
        if (nextProto === "ss") {
          nextCustom = {
            ...nextCustom,
            cipher: nextCustom.cipher || DEFAULT_SS_CIPHER,
            username: "",
            password: patch.password ?? "",
            refreshUrl: "",
          };
        } else if (prevProto === "ss") {
          nextCustom = {
            ...nextCustom,
            cipher: "",
            password: patch.password ?? "",
          };
        }
      }
      return { ...p, custom: nextCustom };
    });
  }, []);

  const applyPaste = useCallback((text: string) => {
    setProxy((p) => {
      if (!text.trim()) {
        return { ...p, paste: text };
      }
      const parsed = parseProxyStringDetailed(text);
      if (!parsed.ok) {
        return { ...p, paste: text };
      }
      const nextProto = parsed.value.protocol ?? p.custom.protocol;
      const base: CustomProxy =
        nextProto === "ss"
          ? {
              ...p.custom,
              username: "",
              password: "",
              refreshUrl: "",
              cipher: DEFAULT_SS_CIPHER,
            }
          : p.custom.protocol === "ss"
            ? {
                ...p.custom,
                cipher: "",
                password: "",
              }
            : p.custom;
      return { ...p, paste: text, custom: { ...base, ...parsed.value } };
    });
  }, []);

  const runTest = useCallback(async () => {
    if (hasProxyError) {
      setShowErrors(true);
      return;
    }
    const config = toProxyConfig(proxy);
    const expectedKey = JSON.stringify(config);
    const seq = ++testSeqRef.current;
    setTest({ status: "testing" });
    try {
      const result = await api.testConnection(config);
      if (seq !== testSeqRef.current || latestProxyKeyRef.current !== expectedKey) return;
      setTest({ status: "done", result });
    } catch (error) {
      if (seq !== testSeqRef.current || latestProxyKeyRef.current !== expectedKey) return;
      setTest({
        status: "done",
        result: { ok: false, latencyMs: null, exitIp: null, country: null, message: errorMessage(error) },
      });
    }
  }, [proxy, hasProxyError]);

  const refreshIp = useCallback(async () => {
    const url = proxy.custom.refreshUrl.trim();
    if (!isValidUrl(url)) {
      setShowErrors(true);
      return;
    }
    setRefresh({ busy: true, message: null, ok: true });
    try {
      setRefresh({ busy: false, message: await api.refreshProxyIp(url), ok: true });
      setTest({ status: "idle" });
    } catch (error) {
      setRefresh({ busy: false, message: errorMessage(error), ok: false });
    }
  }, [proxy.custom.refreshUrl]);

  return {
    proxies,
    proxy,
    setProxy,
    updateCustom,
    applyPaste,
    browser,
    setBrowser,
    startupUrlsText,
    setStartupUrlsText,
    rawErrors: errors,
    errors: visibleErrors,
    showErrors,
    setShowErrors,
    test,
    runTest,
    refresh,
    refreshIp,
  };
}
