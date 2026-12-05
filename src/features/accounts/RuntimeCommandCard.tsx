import { useEffect, useState } from "react";
import { Check, Copy, RefreshCw, Terminal, X } from "lucide-react";
import { Badge, Button, Card, CardHeader, InlineNote, Segmented, Spinner } from "@/components/ui";
import { isTauri } from "@/lib/api";
import { cx } from "@/lib/cx";
import { ENGINE_LABEL } from "@/lib/defaults";
import type { Account, RuntimeLaunchInfo, ShellKind } from "@/lib/types";
import styles from "./RuntimeCommandCard.module.css";

const SHELL_OPTIONS: readonly { value: ShellKind; label: string }[] = [
  { value: "posix", label: "macOS / Linux" },
  { value: "powerShell", label: "PowerShell (Win)" },
  { value: "cmd", label: "CMD (Win)" },
];

const LINK_STATUS_LABEL: Record<string, { label: string; tone: "success" | "accent" | "neutral" | "danger" }> = {
  linked: { label: "软链接", tone: "success" },
  junction: { label: "Junction 联接", tone: "success" },
  hardlinked: { label: "硬链接", tone: "success" },
  copied: { label: "已复制", tone: "accent" },
  existing: { label: "保留现有", tone: "neutral" },
  missingSource: { label: "本机暂无", tone: "neutral" },
  skipped: { label: "已跳过", tone: "neutral" },
  error: { label: "失败", tone: "danger" },
};

export function RuntimeCommandCard({
  account,
  info,
  loading,
  error,
  onRefresh,
  onClose,
}: {
  account: Account;
  info: RuntimeLaunchInfo | null;
  loading: boolean;
  error: string | null;
  onRefresh: () => void;
  onClose: () => void;
}) {
  const [shell, setShell] = useState<ShellKind>(info?.defaultShell ?? "posix");
  const [copied, setCopied] = useState(false);
  const [copiedBridge, setCopiedBridge] = useState(false);

  useEffect(() => {
    if (info?.defaultShell) setShell(info.defaultShell);
    setCopied(false);
    setCopiedBridge(false);
  }, [info, account.id]);

  const command = !info
    ? ""
    : shell === "powerShell"
      ? info.powershellCommand
      : shell === "cmd"
        ? info.cmdCommand
        : info.posixCommand;

  const copyCommand = async () => {
    if (!command || loading) return;
    try {
      await navigator.clipboard.writeText(command);
      setCopied(true);
      setTimeout(() => setCopied(false), 1800);
    } catch {
      setCopied(false);
    }
  };

  const copyBridgeUrl = async () => {
    if (!info?.localSocks5Url) return;
    try {
      await navigator.clipboard.writeText(info.localSocks5Url);
      setCopiedBridge(true);
      setTimeout(() => setCopiedBridge(false), 1800);
    } catch {
      setCopiedBridge(false);
    }
  };

  const boundBrowserLabel =
    info?.browserApplied && info.boundBrowserName
      ? `已绑定浏览器 · ${info.boundBrowserEngine ? ENGINE_LABEL[info.boundBrowserEngine] : ""} ${info.boundBrowserName}`.trim()
      : null;

  return (
    <Card className={styles.card} aria-label="Provider 运行时命令">
      <CardHeader
        title={
          <span className={styles.titleRow}>
            <Terminal size={18} strokeWidth={1.8} className={styles.titleIcon} aria-hidden />
            CLI 运行时 · {account.name}
          </span>
        }
        description={
          <span>
            凭据目录 <span className="mono">{info?.configDir ?? account.runtime?.configDir ?? "自动分配"}</span>
          </span>
        }
        aside={
          <div className={styles.headerActions}>
            {info && (
              <Badge tone={info.proxyApplied ? "success" : "neutral"}>
                {info.proxyApplied ? "已写入代理命令" : "使用系统网络"}
              </Badge>
            )}
            {boundBrowserLabel && <Badge tone="accent">{boundBrowserLabel}</Badge>}
            <Button size="sm" variant="ghost" icon={<RefreshCw size={14} strokeWidth={2} />} loading={loading} onClick={onRefresh}>
              校验目录
            </Button>
            <Button size="sm" variant="ghost" iconOnly aria-label="关闭运行时卡片" icon={<X size={16} strokeWidth={2} />} onClick={onClose} />
          </div>
        }
      />

      {error && (
        <InlineNote tone="danger">准备运行时环境失败：{error}</InlineNote>
      )}

      {loading && !info ? (
        <div className={styles.loading}>
          <Spinner label="正在准备实例目录、本地代理桥接与浏览器启动器…" />
        </div>
      ) : (
        info && (
          <>
            <div className={styles.toolbar}>
              <Segmented size="sm" options={SHELL_OPTIONS} value={shell} onChange={setShell} aria-label="命令格式" />
              <div className={styles.headerActions}>
                {info.localSocks5Url && (
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={copiedBridge ? <Check size={14} strokeWidth={2} /> : <Copy size={14} strokeWidth={2} />}
                    onClick={() => void copyBridgeUrl()}
                    title="复制本地 SOCKS5 地址"
                  >
                    {copiedBridge ? "已复制本地 SOCKS5" : `复制 ${info.localSocks5Url}`}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={loading || !command}
                  icon={copied ? <Check size={14} strokeWidth={2} /> : <Copy size={14} strokeWidth={2} />}
                  onClick={() => void copyCommand()}
                >
                  {copied ? "已复制" : "复制启动命令"}
                </Button>
              </div>
            </div>

            <pre className={cx("mono", styles.commandBox)}>
              <code>{command}</code>
            </pre>

            {info.localSocks5Url && (
              <InlineNote size="micro" tone="muted">
                SS 混合桥接已就绪{!isTauri ? "（预览模拟）" : ""}：本地 SOCKS5{" "}
                <span className="mono">{info.localSocks5Url}</span>，CLI 通过同端口 HTTP CONNECT（
                <span className="mono">{info.localHttpUrl ?? info.localSocks5Url.replace(/^socks5:\/\//, "http://")}</span>
                ）出站。仅本机 127.0.0.1 可达；需保持 CCDuo 运行，重启 CCDuo 后请重新复制命令。
              </InlineNote>
            )}

            {info.settingsBrowserOverride && (
              <InlineNote size="micro" tone="danger">
                检测到 settings.json 配置了 <span className="mono">"browser": "{info.settingsBrowserOverride}"</span>，其优先级高于环境变量 BROWSER，可能导致 Claude CLI 未按 CCDuo 绑定浏览器打开链接。
              </InlineNote>
            )}

            {!info.browserApplied && (
              <InlineNote size="micro" tone="muted">
                {info.boundBrowserName
                  ? "未开启「绑定专用浏览器」或本机未找到对应浏览器内核，Claude CLI 打开链接时将使用系统默认浏览器。"
                  : "当前账号尚未关联专用浏览器窗口，Claude CLI 打开链接时将使用系统默认浏览器。"}
              </InlineNote>
            )}

            {info.linkOutcomes.length > 0 ? (
              <div className={styles.assets}>
                <span className={styles.assetsLabel}>共享工作区资产（~/.claude）：</span>
                <div className={styles.assetChips}>
                  {info.linkOutcomes.map((item) => {
                    const meta = LINK_STATUS_LABEL[item.status] ?? { label: item.status, tone: "neutral" as const };
                    return (
                      <span key={item.name} className={styles.chip} title={item.detail ?? undefined}>
                        <span className="mono">{item.name}</span>
                        <Badge tone={meta.tone}>{meta.label}</Badge>
                      </span>
                    );
                  })}
                </div>
              </div>
            ) : (
              <InlineNote size="micro">
                {account.runtime?.externalConfig
                  ? "此实例直接指向已有配置目录（T3 Code / 默认目录），CCDuo 仅只读复用，不改写内部文件。"
                  : "当前实例配置为完全隔离模式，不共享 ~/.claude 工作区资产。"}
              </InlineNote>
            )}
          </>
        )
      )}
    </Card>
  );
}
