import { useEffect, useState } from "react";
import { Check, Copy, RefreshCw, Terminal, X } from "lucide-react";
import { Badge, Button, Card, CardHeader, InlineNote, Segmented, Spinner } from "@/components/ui";
import { cx } from "@/lib/cx";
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

  useEffect(() => {
    if (info?.defaultShell) setShell(info.defaultShell);
    setCopied(false);
  }, [info]);

  const command = !info
    ? ""
    : shell === "powerShell"
      ? info.powershellCommand
      : shell === "cmd"
        ? info.cmdCommand
        : info.posixCommand;

  const copyCommand = async () => {
    if (!command) return;
    try {
      await navigator.clipboard.writeText(command);
      setCopied(true);
      setTimeout(() => setCopied(false), 1800);
    } catch {
      setCopied(false);
    }
  };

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
                {info.proxyApplied ? "已注入账号代理" : "使用系统网络"}
              </Badge>
            )}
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
          <Spinner label="正在准备实例目录与工作区链接…" />
        </div>
      ) : (
        info && (
          <>
            <div className={styles.toolbar}>
              <Segmented size="sm" options={SHELL_OPTIONS} value={shell} onChange={setShell} aria-label="命令格式" />
              <Button
                size="sm"
                variant="secondary"
                icon={copied ? <Check size={14} strokeWidth={2} /> : <Copy size={14} strokeWidth={2} />}
                onClick={() => void copyCommand()}
              >
                {copied ? "已复制" : "复制启动命令"}
              </Button>
            </div>

            <pre className={cx("mono", styles.commandBox)}>
              <code>{command}</code>
            </pre>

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
