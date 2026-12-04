import { Terminal, UserRound } from "lucide-react";
import { Badge, Button, IconTile, Spinner } from "@/components/ui";
import { modelLabel } from "@/lib/defaults";
import { proxyLabel } from "@/lib/proxy";
import type { Account, PoolProxy } from "@/lib/types";
import { cx } from "@/lib/cx";
import styles from "./AccountTable.module.css";

function identityLabel(account: Account): string {
  return account.identity ? `身份 · ${account.identity.label}` : account.status === "pendingLogin" ? "等待登录" : "空身份";
}

function runtimeScopeLabel(account: Account): string {
  const rt = account.runtime;
  if (rt?.t3InstanceId) return `T3 · ${rt.t3InstanceId}`;
  if (account.id === "default" || rt?.externalConfig) return "本机 ~/.claude";
  if (rt?.workspaceMode === "isolated") return "独立凭据 · 完全隔离";
  return "独立凭据 · 共享工作区";
}

export function AccountTable({
  accounts,
  proxies,
  currentId,
  busyId,
  activeRuntimeId,
  loading,
  onSwitch,
  onInspectRuntime,
  onLinkWindow,
}: {
  accounts: readonly Account[];
  proxies: readonly PoolProxy[];
  currentId: string;
  busyId: string | null;
  activeRuntimeId: string | null;
  loading: boolean;
  onSwitch: (id: string) => void;
  onInspectRuntime: (account: Account) => void;
  onLinkWindow: (id: string) => void;
}) {
  return (
    <div className={styles.table} role="table" aria-label="我的账号">
      <div className={cx(styles.row, styles.head)} role="row">
        <span role="columnheader">账号 / 独立身份</span>
        <span role="columnheader">Provider 运行时</span>
        <span role="columnheader">代理配置</span>
        <span role="columnheader">浏览器窗口</span>
        <span role="columnheader" className={styles.headAction}>
          操作
        </span>
      </div>

      {loading && (
        <div className={styles.placeholder}>
          <Spinner label="正在读取账号" />
        </div>
      )}

      {accounts.map((account) => {
        const current = account.id === currentId;
        const inspecting = account.id === activeRuntimeId;
        const model = modelLabel(account.runtime?.defaultModel);
        const effort = account.runtime?.effort ? ` · ${account.runtime.effort}` : "";

        return (
          <div key={account.id} className={styles.row} role="row" aria-current={current || undefined}>
            <div className={styles.account} role="cell">
              <IconTile tone={current ? "accent" : "neutral"}>
                <UserRound size={17} strokeWidth={1.6} />
              </IconTile>
              <div className={styles.accountText}>
                <div className={styles.nameRow}>
                  <span className={styles.name}>{account.name}</span>
                  {account.source === "t3Code" && <Badge tone="neutral">T3 Code</Badge>}
                </div>
                <span className={cx(styles.sub, account.status === "pendingLogin" && styles.pending)}>{identityLabel(account)}</span>
              </div>
            </div>

            <div role="cell" className={styles.runtimeCell}>
              <span className={styles.value}>
                {model}
                {effort}
              </span>
              <span className={styles.sub}>{runtimeScopeLabel(account)}</span>
            </div>

            <span role="cell" className={styles.value}>
              {proxyLabel(account.proxy, proxies)}
            </span>

            <div role="cell" className={styles.windowCell}>
              {account.browser?.name ? (
                <span className={styles.value}>{account.browser.name}</span>
              ) : (
                <button type="button" className={styles.linkAction} onClick={() => onLinkWindow(account.id)}>
                  + 关联窗口
                </button>
              )}
            </div>

            <div role="cell" className={styles.action}>
              <Button
                variant={inspecting ? "secondary" : "ghost"}
                size="sm"
                icon={<Terminal size={14} strokeWidth={1.8} />}
                onClick={() => onInspectRuntime(account)}
              >
                CLI
              </Button>
              {current ? (
                <Badge tone="accent">当前使用</Badge>
              ) : (
                <Button
                  variant="ghost"
                  size="sm"
                  className={styles.switch}
                  loading={busyId === account.id}
                  disabled={!!busyId}
                  onClick={() => onSwitch(account.id)}
                >
                  切换
                </Button>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}
