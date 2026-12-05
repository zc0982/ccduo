import { Terminal, Trash2, UserRound } from "lucide-react";
import { Badge, Button, IconTile, Spinner, Tooltip } from "@/components/ui";
import { modelLabel } from "@/lib/defaults";
import { proxyLabel } from "@/lib/proxy";
import type { Account, BrowserWindow, PoolProxy } from "@/lib/types";
import { cx } from "@/lib/cx";
import styles from "./AccountTable.module.css";

export function identityLabel(account: Account): string {
  if (!account.identity) {
    if (account.runtime?.configBindMode === "unverifiedExternal") {
      return "外部实例 · 无法自动验证";
    }
    return account.status === "pendingLogin" ? "等待登录" : "空身份";
  }
  const { label, plan } = account.identity;
  if (plan && !label.includes(plan)) {
    return `身份 · ${label} · ${plan}`;
  }
  return `身份 · ${label}`;
}

function runtimeScopeLabel(account: Account): string {
  const rt = account.runtime;
  if (rt?.t3InstanceId) {
    return rt.configBindMode === "unverifiedExternal" && !rt.configDir.trim()
      ? `T3 · ${rt.t3InstanceId} · 未指定目录`
      : `T3 · ${rt.t3InstanceId}`;
  }
  if (account.id === "default" || rt?.externalConfig) return "本机 ~/.claude";
  if (rt?.workspaceMode === "isolated") return "独立凭据 · 完全隔离";
  return "独立凭据 · 共享工作区";
}

export function AccountTable({
  accounts,
  windows,
  proxies,
  currentId,
  busyId,
  activeRuntimeId,
  loading,
  onSwitch,
  onDelete,
  onInspectRuntime,
  onLinkWindow,
  onOpenWindow,
}: {
  accounts: readonly Account[];
  windows: readonly BrowserWindow[];
  proxies: readonly PoolProxy[];
  currentId: string;
  busyId: string | null;
  activeRuntimeId: string | null;
  loading: boolean;
  onSwitch: (id: string) => void;
  onDelete: (account: Account) => void;
  onInspectRuntime: (account: Account) => void;
  onLinkWindow: (id: string) => void;
  onOpenWindow: (windowId: string) => void;
}) {
  return (
    <div className={styles.tableScroll} tabIndex={0} role="region" aria-label="我的账号列表">
      <table className={styles.table}>
        <caption className="visually-hidden">我的账号列表</caption>
        <colgroup>
          <col className={styles.accountCol} />
          <col className={styles.runtimeCol} />
          <col className={styles.proxyCol} />
          <col className={styles.windowCol} />
          <col className={styles.actionCol} />
        </colgroup>
        <thead>
          <tr>
            <th scope="col">账号 / 独立身份</th>
            <th scope="col">Provider 运行时</th>
            <th scope="col">代理配置</th>
            <th scope="col">浏览器窗口</th>
            <th scope="col" className={styles.headAction}>
              操作
            </th>
          </tr>
        </thead>
        <tbody>
          {loading && (
            <tr>
              <td colSpan={5} className={styles.placeholderCell}>
                <div className={styles.placeholder}>
                  <Spinner label="正在读取账号" />
                </div>
              </td>
            </tr>
          )}

          {accounts.map((account) => {
            const current = account.id === currentId;
            const inspecting = account.id === activeRuntimeId;
            const linkedWindow = windows.find((w) => w.accountId === account.id);
            const model = modelLabel(account.runtime?.defaultModel);
            const effort = account.runtime?.effort ? ` · ${account.runtime.effort}` : "";

            return (
              <tr key={account.id} className={styles.row} aria-current={current ? "true" : undefined}>
                <th scope="row">
                  <div className={styles.account}>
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
                </th>

                <td>
                  <div className={styles.runtimeCell}>
                    <span className={styles.value}>
                      {model}
                      {effort}
                    </span>
                    <span className={styles.sub}>{runtimeScopeLabel(account)}</span>
                  </div>
                </td>

                <td>
                  <span className={styles.value}>{proxyLabel(account.proxy, proxies)}</span>
                </td>

                <td>
                  <div className={styles.windowCell}>
                    {linkedWindow ? (
                      <button
                        type="button"
                        className={styles.windowLink}
                        title="打开该浏览器窗口设置"
                        onClick={() => onOpenWindow(linkedWindow.id)}
                      >
                        {linkedWindow.profile.name}
                      </button>
                    ) : account.browser?.name ? (
                      <span className={styles.value}>{account.browser.name}</span>
                    ) : (
                      <button type="button" className={styles.linkAction} onClick={() => onLinkWindow(account.id)}>
                        + 关联窗口
                      </button>
                    )}
                  </div>
                </td>

                <td>
                  <div className={styles.action}>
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
                    {account.id !== "default" ? (
                      <Tooltip content="删除账号" side="top">
                        <Button
                          variant="ghost"
                          size="sm"
                          iconOnly
                          className={styles.deleteBtn}
                          icon={<Trash2 size={14} strokeWidth={1.8} />}
                          aria-label={`删除账号 ${account.name}`}
                          disabled={!!busyId}
                          onClick={() => onDelete(account)}
                        />
                      </Tooltip>
                    ) : (
                      <span className={styles.deleteSpacer} aria-hidden />
                    )}
                  </div>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
