import { useCallback, useEffect, useRef, useState } from "react";
import { Check, CircleSlash, Folder, Plus, RefreshCw, ScanSearch, ShieldCheck, Terminal, UserRound } from "lucide-react";
import { useNavigate } from "react-router-dom";
import { Page } from "@/components/layout/Page";
import { Badge, Button, Card, Dialog, IconTile, InlineNote, Toggle } from "@/components/ui";
import { api, errorMessage, isTauri } from "@/lib/api";
import { modelLabel } from "@/lib/defaults";
import { proxyLabel } from "@/lib/proxy";
import { useAppData } from "@/lib/store";
import type { Account, T3DetectionSummary, T3DiscoveredInstance } from "@/lib/types";
import {
  createIdentityRefreshController,
  createRuntimeSwitchController,
  formatRefreshErrorNotice,
  formatRefreshResultNotice,
  type IdentityRefreshControllerOptions,
  type RefreshNotice,
  type RuntimeLaunchState,
  type RuntimeSwitchControllerOptions,
} from "./accountRefresh";
import { AccountTable } from "./AccountTable";
import { RuntimeCommandCard } from "./RuntimeCommandCard";
import { T3ScanPanel } from "./T3ScanPanel";
import styles from "./AccountsPage.module.css";

export function AccountsPage() {
  const navigate = useNavigate();
  const { snapshot, currentAccount, setSnapshot, putAccount, loadError, refresh } = useAppData();
  const [busyId, setBusyId] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [refreshingIdentity, setRefreshingIdentity] = useState(false);
  const [refreshNotice, setRefreshNotice] = useState<RefreshNotice | null>(null);

  const [detection, setDetection] = useState<T3DetectionSummary | null>(null);
  const [dismissedBanner, setDismissedBanner] = useState(false);
  const [scanOpen, setScanOpen] = useState(false);
  const [scanLoading, setScanLoading] = useState(false);
  const [scanError, setScanError] = useState<string | null>(null);
  const [discovered, setDiscovered] = useState<T3DiscoveredInstance[]>([]);
  const [importing, setImporting] = useState(false);

  const [runtimeView, setRuntimeView] = useState<RuntimeLaunchState>({
    targetId: null,
    runtimeState: null,
    loading: false,
    error: null,
  });

  const refreshOptionsRef = useRef<IdentityRefreshControllerOptions | null>(null);
  refreshOptionsRef.current = {
    run: () => api.refreshAccountsIdentity(),
    onStart: ({ silent }) => {
      if (!silent) {
        setActionError(null);
        setRefreshNotice(null);
      }
    },
    onBusyChange: setRefreshingIdentity,
    onSuccess: (res, { silent }) => {
      setSnapshot(res.snapshot);
      if (!silent) {
        setRefreshNotice(formatRefreshResultNotice(res));
      }
    },
    onError: (error, { silent }) => {
      if (!silent) {
        setActionError(errorMessage(error));
        setRefreshNotice(formatRefreshErrorNotice(error));
      }
    },
  };
  const refreshControllerRef = useRef<ReturnType<typeof createIdentityRefreshController> | null>(null);
  if (!refreshControllerRef.current) {
    refreshControllerRef.current = createIdentityRefreshController(() => refreshOptionsRef.current!);
  }

  const runtimeOptionsRef = useRef<RuntimeSwitchControllerOptions | null>(null);
  runtimeOptionsRef.current = {
    load: (accountId) => api.getRuntimeLaunchInfo(accountId),
    onStateChange: setRuntimeView,
    onAccountUpdated: putAccount,
  };
  const runtimeControllerRef = useRef<ReturnType<typeof createRuntimeSwitchController> | null>(null);
  if (!runtimeControllerRef.current) {
    runtimeControllerRef.current = createRuntimeSwitchController(() => runtimeOptionsRef.current!);
  }

  const [deleteTarget, setDeleteTarget] = useState<Account | null>(null);
  const [removeRuntimeData, setRemoveRuntimeData] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  const refreshDetection = useCallback(async () => {
    try {
      setDetection(await api.detectT3Instances());
    } catch {
      setDetection(null);
    }
  }, []);

  useEffect(() => {
    if (!snapshot) return;
    void refreshDetection();
  }, [snapshot?.accounts.length, refreshDetection]);

  const refreshIdentity = useCallback(
    (options?: { silent?: boolean }) => refreshControllerRef.current!.trigger(options),
    [],
  );

  const hasSnapshot = Boolean(snapshot);
  useEffect(() => {
    if (!hasSnapshot) return;
    refreshControllerRef.current?.seedLastRefresh();
    const handleFocus = () => void refreshIdentity({ silent: true });
    const handleVisibility = () => {
      if (document.visibilityState === "visible") {
        void refreshIdentity({ silent: true });
      }
    };
    window.addEventListener("focus", handleFocus);
    document.addEventListener("visibilitychange", handleVisibility);
    return () => {
      window.removeEventListener("focus", handleFocus);
      document.removeEventListener("visibilitychange", handleVisibility);
    };
  }, [hasSnapshot, refreshIdentity]);

  const runScan = useCallback(async () => {
    setScanLoading(true);
    setScanError(null);
    try {
      const items = await api.scanT3Instances();
      setDiscovered(items);
      void refreshDetection();
    } catch (error) {
      setScanError(errorMessage(error));
    } finally {
      setScanLoading(false);
    }
  }, [refreshDetection]);

  const openScan = () => {
    setScanOpen(true);
    void runScan();
  };

  const importSelected = async (instanceIds: string[]) => {
    if (!instanceIds.length) return;
    setImporting(true);
    setScanError(null);
    try {
      const next = await api.importT3Instances(instanceIds);
      setSnapshot(next);
      await runScan();
      setScanOpen(false);
    } catch (error) {
      setScanError(errorMessage(error));
    } finally {
      setImporting(false);
    }
  };

  const loadRuntimeInfo = useCallback(
    (accountId: string) => runtimeControllerRef.current!.select(accountId),
    [],
  );

  const inspectRuntime = (account: Account) => {
    void runtimeControllerRef.current?.toggle(account.id);
  };

  const switchTo = async (id: string) => {
    setBusyId(id);
    setActionError(null);
    try {
      setSnapshot(await api.switchAccount(id));
    } catch (error) {
      setActionError(errorMessage(error));
    } finally {
      setBusyId(null);
    }
  };

  const requestDelete = (account: Account) => {
    setDeleteError(null);
    setRemoveRuntimeData(false);
    setDeleteTarget(account);
  };

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    const target = deleteTarget;
    const canRemoveRuntime = target.id !== "default" && !target.runtime?.externalConfig;
    setDeleting(true);
    setDeleteError(null);
    try {
      const next = await api.deleteAccount(target.id, canRemoveRuntime && removeRuntimeData);
      setSnapshot(next);
      runtimeControllerRef.current?.clearIfTarget(target.id);
      setDeleteTarget(null);
      void refreshDetection();
    } catch (error) {
      setDeleteError(errorMessage(error));
    } finally {
      setDeleting(false);
    }
  };

  /** 关联本人身份：open the current account's window at the Claude login page. */
  const linkIdentity = async () => {
    if (!currentAccount) return;
    if (!currentAccount.browser) {
      navigate(`/accounts/new?accountId=${encodeURIComponent(currentAccount.id)}`);
      return;
    }
    setBusyId(currentAccount.id);
    setActionError(null);
    try {
      putAccount(await api.launchBrowser(currentAccount.id));
    } catch (error) {
      setActionError(errorMessage(error));
    } finally {
      setBusyId(null);
    }
  };

  const accounts = snapshot?.accounts ?? [];
  const runtimeTarget = accounts.find((a) => a.id === runtimeView.targetId) ?? null;
  const deleteLinkedWindow = deleteTarget
    ? (snapshot?.windows ?? []).find((w) => w.accountId === deleteTarget.id) ?? null
    : null;
  const deleteIsCurrent = deleteTarget ? deleteTarget.id === snapshot?.currentAccountId : false;
  const deleteIsManagedLocal = Boolean(
    deleteTarget && deleteTarget.id !== "default" && !deleteTarget.runtime?.externalConfig,
  );

  return (
    <Page
      crumbs={[{ label: "个人工作区", to: "/workspace" }, { label: "账号管理" }]}
      title="账号管理"
      subtitle="每个账号绑定独立身份、浏览器代理与 Claude Provider 运行时实例，工作区资产持续保留。"
      actions={
        <Button variant="primary" icon={<Plus strokeWidth={2} />} onClick={() => navigate("/accounts/new")} className={styles.addButton}>
          添加账号
        </Button>
      }
      footer={{ note: isTauri ? "账号数据仅保存在本机。" : "所有账号与检测数值均为设计演示" }}
    >
      {loadError && (
        <Card className={styles.loadError}>
          <InlineNote tone="danger">读取账号失败：{loadError}</InlineNote>
          <Button size="sm" onClick={() => void refresh()}>
            重试
          </Button>
        </Card>
      )}

      {detection && detection.unimported > 0 && !dismissedBanner && !scanOpen && (
        <Card accent className={styles.t3Banner} aria-label="发现 T3 Code 实例">
          <IconTile size={36} tone="accent">
            <ScanSearch size={18} strokeWidth={1.7} />
          </IconTile>
          <div className={styles.t3BannerText}>
            <p className={styles.t3BannerTitle}>
              检测到本机 T3 Code 中有 {detection.unimported} 个未导入的 Claude 实例
            </p>
            <p className={styles.t3BannerHint}>
              只读扫描并导入为 CCDuo 账号，导入后可继续为每个实例绑定独立浏览器窗口与代理。
            </p>
          </div>
          <div className={styles.t3BannerActions}>
            <Button variant="secondary" size="sm" onClick={openScan}>
              扫描并查看
            </Button>
            <Button variant="ghost" size="sm" onClick={() => setDismissedBanner(true)}>
              暂不提示
            </Button>
          </div>
        </Card>
      )}

      {scanOpen && (
        <T3ScanPanel
          instances={discovered}
          rootPath={detection?.rootPath ?? null}
          loading={scanLoading}
          importing={importing}
          error={scanError}
          onRescan={() => void runScan()}
          onImport={(ids) => void importSelected(ids)}
          onClose={() => setScanOpen(false)}
        />
      )}

      {/* 当前身份 */}
      <Card className={styles.current} aria-label="当前账号">
        <IconTile size={56} bordered tone={currentAccount?.identity ? "accent" : "neutral"}>
          {currentAccount?.identity ? <UserRound size={26} strokeWidth={1.6} /> : <CircleSlash size={26} strokeWidth={1.6} />}
        </IconTile>
        <div className={styles.currentText}>
          <div className={styles.eyebrowRow}>
            <p className={styles.eyebrow}>当前账号 · {currentAccount?.name ?? "—"}</p>
            <Badge tone="accent">当前使用</Badge>
            {currentAccount?.identity?.plan && <Badge tone="success">{currentAccount.identity.plan}</Badge>}
            {currentAccount?.source === "t3Code" && <Badge tone="neutral">T3 Code</Badge>}
          </div>
          <p className={styles.identityName}>{currentAccount?.identity?.label ?? "空身份"}</p>
          <div className={styles.identityHint}>
            <span>
              {currentAccount?.identity
                ? `已关联 Claude 身份 · 代理：${proxyLabel(currentAccount.proxy, snapshot?.proxies ?? [])}`
                : currentAccount?.runtime?.configBindMode === "unverifiedExternal"
                  ? "此外部实例未指定配置目录，暂无法自动核验登录状态"
                  : currentAccount?.status === "pendingLogin"
                    ? "等待在关联浏览器中完成 Claude 登录"
                    : "尚未检测到 Claude 登录身份，可在终端登录 Claude Code 或关联浏览器窗口"}
            </span>
            {currentAccount && (
              <>
                <span className={styles.hintDot} aria-hidden>
                  ·
                </span>
                <span>运行时：{modelLabel(currentAccount.runtime?.defaultModel)}</span>
              </>
            )}
          </div>
        </div>
        <div className={styles.currentActions}>
          {currentAccount && (
            <Button variant="ghost" size="sm" icon={<Terminal size={15} strokeWidth={1.8} />} onClick={() => inspectRuntime(currentAccount)}>
              CLI 启动
            </Button>
          )}
          {!currentAccount?.identity && (
            <Button variant="secondary" size="sm" loading={busyId === currentAccount?.id} onClick={() => void linkIdentity()}>
              {currentAccount?.browser ? "关联本人身份" : "关联浏览器窗口"}
            </Button>
          )}
        </div>
      </Card>

      {/* 我的账号 */}
      <div className={styles.sectionHead}>
        <h2 className={styles.sectionTitle}>我的账号</h2>
        <span className={styles.count}>{accounts.length} 个账号</span>
        <div className={styles.sectionActions}>
          <Button
            variant="ghost"
            size="sm"
            icon={<RefreshCw size={14} strokeWidth={2} aria-hidden />}
            loading={refreshingIdentity}
            onClick={() => void refreshIdentity()}
          >
            刷新状态
          </Button>
          <Button
            variant="ghost"
            size="sm"
            icon={<ScanSearch size={14} strokeWidth={2} aria-hidden />}
            onClick={openScan}
          >
            扫描 T3 实例
          </Button>
        </div>
      </div>
      {refreshNotice && (
        <InlineNote
          tone={refreshNotice.tone}
          role={refreshNotice.tone === "danger" ? "alert" : "status"}
          ariaLive={refreshNotice.tone === "danger" ? "assertive" : "polite"}
          className={styles.actionError}
        >
          {refreshNotice.text}
        </InlineNote>
      )}
      {actionError && !refreshNotice && (
        <InlineNote tone="danger" role="alert" ariaLive="assertive" className={styles.actionError}>
          {actionError}
        </InlineNote>
      )}
      <AccountTable
        accounts={accounts}
        windows={snapshot?.windows ?? []}
        proxies={snapshot?.proxies ?? []}
        currentId={snapshot?.currentAccountId ?? ""}
        busyId={busyId}
        activeRuntimeId={runtimeView.targetId}
        loading={!snapshot && !loadError}
        onSwitch={(id) => void switchTo(id)}
        onDelete={requestDelete}
        onInspectRuntime={inspectRuntime}
        onLinkWindow={(id) => navigate(`/accounts/new?accountId=${encodeURIComponent(id)}`)}
        onOpenWindow={(windowId) => navigate(`/windows/${encodeURIComponent(windowId)}/settings`)}
      />

      {runtimeTarget && (
        <RuntimeCommandCard
          account={runtimeTarget}
          info={runtimeView.runtimeState?.accountId === runtimeTarget.id ? runtimeView.runtimeState.info : null}
          loading={runtimeView.loading}
          error={runtimeView.error}
          onRefresh={() => void loadRuntimeInfo(runtimeTarget.id)}
          onClose={() => runtimeControllerRef.current?.close()}
        />
      )}

      {/* 工作区保持不变 */}
      <section className={styles.workspace} aria-label="工作区">
        <div className={styles.workspaceIntro}>
          <h2 className={styles.workspaceTitle}>
            <Folder size={26} strokeWidth={1.6} aria-hidden />
            个人工作区
          </h2>
          <p className={styles.workspaceHint}>每个实例凭据隔离，Skills / Plugins / 项目记录持续共享。</p>
        </div>
        <ul className={styles.keeps}>
          {["Skills 与命令 · 插件 · MCP", "个人设置 · 项目记录 · 会话历史", "缓存与日志"].map((item) => (
            <li key={item}>
              <Check size={16} strokeWidth={2} aria-hidden />
              {item}
            </li>
          ))}
        </ul>
        <Button variant="secondary" size="sm" className={styles.workspaceButton} onClick={() => navigate("/workspace")}>
          查看工作区
        </Button>
      </section>

      <InlineNote icon={<ShieldCheck size={20} strokeWidth={1.6} />} className={styles.note}>
        每个账号的浏览器 Profile、代理出口与 CLAUDE_CONFIG_DIR 凭据相互隔离，个人工作区资产跨实例共享。
      </InlineNote>

      <Dialog
        open={!!deleteTarget}
        onOpenChange={(open) => {
          if (!open && !deleting) {
            setDeleteTarget(null);
            setDeleteError(null);
          }
        }}
        title={deleteTarget ? `删除账号「${deleteTarget.name}」？` : "删除账号"}
        description={
          deleteTarget?.source === "t3Code"
            ? "仅从 CCDuo 列表中移除，不会删除 T3 Code 本身的实例和配置，之后可随时重新扫描导入。"
            : "删除后将从账号列表中移除，共享的技能、插件和项目记录会继续保留。"
        }
        footer={
          <>
            <Button
              variant="secondary"
              autoFocus
              onClick={() => {
                setDeleteTarget(null);
                setDeleteError(null);
              }}
              disabled={deleting}
            >
              取消
            </Button>
            <Button variant="danger" loading={deleting} onClick={() => void confirmDelete()}>
              确认删除
            </Button>
          </>
        }
      >
        <div className={styles.dialogBody}>
          {deleteIsCurrent && (
            <InlineNote tone="accent">当前正在使用此账号，删除后会自动切回「默认账号」。</InlineNote>
          )}
          {deleteLinkedWindow && (
            <InlineNote tone="muted">
              已关联的浏览器窗口「{deleteLinkedWindow.profile.name}」不会被删除，只会解除与该账号的绑定。
            </InlineNote>
          )}
          {deleteIsManagedLocal && (
            <div className={styles.dialogToggle}>
              <div className={styles.dialogToggleText}>
                <span className={styles.dialogToggleTitle}>同时清理该账号的独立登录配置</span>
                <span className={styles.dialogToggleHint}>只删除本账号独立的登录文件，不影响共享工作区内容</span>
              </div>
              <Toggle
                checked={removeRuntimeData}
                onChange={setRemoveRuntimeData}
                aria-label="同时清理该账号的独立登录配置"
              />
            </div>
          )}
          {deleteError && <InlineNote tone="danger">{deleteError}</InlineNote>}
        </div>
      </Dialog>
    </Page>
  );
}
