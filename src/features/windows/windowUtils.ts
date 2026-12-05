import type { BrowserWindow, PoolProxy, ProxyConfig, WindowExitCheck } from "@/lib/types";
import { formatHostPort, formatProtocolBadge } from "@/lib/proxy";

export const DEFAULT_WINDOW_GROUP = "默认分组";

const INVALID_GROUP_RE = /[/\\:*?"<>|\x00-\x1f]/;

export function validateGroupName(raw: string): string | undefined {
  const trimmed = raw.trim();
  if (!trimmed) return undefined;
  if ([...trimmed].length > 24) return "环境分组名称不能超过 24 个字符";
  if (INVALID_GROUP_RE.test(trimmed)) {
    return '环境分组不能包含 / \\ : * ? " < > | 等特殊字符';
  }
  return undefined;
}

export function validateWindowName(raw: string, takenNames: readonly string[]): string | undefined {
  const trimmed = raw.trim();
  if (!trimmed) return "请填写浏览器名称";
  if ([...trimmed].length > 40) return "浏览器名称不能超过 40 个字符";
  if (takenNames.some((n) => n.trim() === trimmed)) return `浏览器窗口“${trimmed}”已存在`;
  return undefined;
}

export function nextEnvCode(windows: readonly Pick<BrowserWindow, "code">[]): string {
  const max = windows.reduce((acc, w) => {
    const num = Number(w.code.replace(/^ENV-/, ""));
    return Number.isFinite(num) ? Math.max(acc, num) : acc;
  }, 0);
  return `ENV-${String(max + 1).padStart(2, "0")}`;
}

export function collectWindowGroups(windows: readonly Pick<BrowserWindow, "group">[]): string[] {
  const seen = new Set<string>();
  const groups: string[] = [];
  for (const win of windows) {
    const g = win.group.trim() || DEFAULT_WINDOW_GROUP;
    if (!seen.has(g)) {
      seen.add(g);
      groups.push(g);
    }
  }
  return groups;
}

export function formatProxySummary(proxy: ProxyConfig, pool: readonly PoolProxy[]): { name: string; detail: string } {
  if (proxy.mode === "system") {
    return { name: "当前网络", detail: "跟随系统连接" };
  }
  if (proxy.mode === "custom" && proxy.custom) {
    const rawHost = proxy.custom.host.trim();
    const displayHost = rawHost.includes(":") && !rawHost.startsWith("[") ? `[${rawHost}]` : rawHost;
    return {
      name: displayHost || "自定义代理",
      detail: `${formatProtocolBadge(proxy.custom.protocol, proxy.custom.cipher)} / ${proxy.custom.port ?? "—"}`,
    };
  }
  const found = pool.find((p) => p.id === proxy.poolProxyId);
  if (!found) {
    return { name: "代理不可用", detail: "请检查代理池配置" };
  }
  return {
    name: found.name,
    detail: `${formatProtocolBadge(found.protocol, found.cipher)} / ${formatHostPort(found.host, found.port)}`,
  };
}

export function formatExitRegion(
  check: WindowExitCheck | null | undefined,
  proxy: ProxyConfig,
): { primary: string; secondary: string; tone: "ok" | "error" | "idle" } {
  if (!check) {
    return proxy.mode === "system"
      ? { primary: "跟随当前网络", secondary: "点击可实测出口 IP", tone: "idle" }
      : { primary: "尚未检测", secondary: "出口区域以实测为准", tone: "idle" };
  }
  if (!check.ok) {
    return { primary: "连接异常", secondary: check.message || "出口检测未通过", tone: "error" };
  }
  const locationParts = [check.country, check.city || check.region].filter(Boolean);
  const primary = locationParts.length ? locationParts.join(" · ") : "已实测";
  const detailParts = [check.exitIp, check.latencyMs != null ? `${check.latencyMs} ms` : null].filter(Boolean);
  return {
    primary,
    secondary: detailParts.length ? detailParts.join(" · ") : check.message,
    tone: "ok",
  };
}

export function hasCustomProxyAuth(proxy: ProxyConfig): boolean {
  return (
    proxy.mode === "custom" &&
    proxy.custom?.protocol !== "ss" &&
    Boolean(proxy.custom?.username.trim())
  );
}

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

export function formatTimestamp(ms: number | null | undefined): string {
  if (!ms) return "尚未记录";
  const date = new Date(ms);
  if (Number.isNaN(date.getTime())) return "尚未记录";
  return date.toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
}
