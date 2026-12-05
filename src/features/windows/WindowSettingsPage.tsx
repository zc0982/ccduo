import { useEffect, useMemo, useState } from "react";
import { Activity, PanelsTopLeft, Square, Trash2 } from "lucide-react";
import { useNavigate, useParams } from "react-router-dom";
import { Page } from "@/components/layout/Page";
import { Button, Card, Dialog, InlineNote, Spinner, Toggle } from "@/components/ui";
import { BasicSettingsPanel } from "@/features/add-account/BasicSettingsPanel";
import { WindowProxyPanel } from "@/features/add-account/WindowProxyPanel";
import addAccountStyles from "@/features/add-account/AddAccount.module.css";
import { api, errorMessage, isTauri } from "@/lib/api";
import { useAppData } from "@/lib/store";
import { useWindowForm } from "./useWindowForm";
import { WindowMetaCard } from "./WindowMetaCard";
import { collectWindowGroups, DEFAULT_WINDOW_GROUP } from "./windowUtils";
import styles from "./WindowForm.module.css";

/** 08 · 环境设置 */
export function WindowSettingsPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const { snapshot, loadError, windowStatuses, setSnapshot, refreshWindowStatuses, putWindowStatus } = useAppData();

  useEffect(() => {
    void refreshWindowStatuses();
  }, [id, refreshWindowStatuses]);

  const windows = snapshot?.windows ?? [];
  const editingWindow = useMemo(
    () => (id ? windows.find((w) => w.id === id) ?? null : null),
    [id, windows],
  );
  const form = useWindowForm(editingWindow);

  const [savedFeedback, setSavedFeedback] = useState<string | null>(null);
  const [actionBusy, setActionBusy] = useState(false);
  const [actionFeedback, setActionFeedback] = useState<{ error: boolean; text: string } | null>(null);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [removeProfileData, setRemoveProfileData] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  const existingGroups = useMemo(() => collectWindowGroups(windows), [windows]);
  const groupCounts = useMemo(() => {
    const map = new Map<string, number>();
    for (const w of windows) {
      const g = w.group.trim() || DEFAULT_WINDOW_GROUP;
      map.set(g, (map.get(g) ?? 0) + 1);
    }
    return map;
  }, [windows]);

  if (!snapshot && !loadError) {
    return (
      <Page
        crumbs={[{ label: "个人工作区", to: "/workspace" }, { label: "浏览器窗口", to: "/windows" }, { label: "环境设置" }]}
        title="环境设置"
        subtitle="正在读取窗口配置…"
      >
        <Card className={styles.notFoundCard}>
          <Spinner label="正在读取浏览器窗口" />
        </Card>
      </Page>
    );
  }

  if (!editingWindow) {
    return (
      <Page
        crumbs={[{ label: "个人工作区", to: "/workspace" }, { label: "浏览器窗口", to: "/windows" }, { label: "环境设置" }]}
        title="未找到浏览器窗口"
        subtitle="该环境可能已被删除或尚未创建。"
      >
        <Card className={styles.notFoundCard}>
          <div className={styles.notFoundInner}>
            <PanelsTopLeft size={28} strokeWidth={1.6} color="var(--color-accent)" aria-hidden />
            <p className={styles.notFoundTitle}>浏览器窗口不存在</p>
            <p className={styles.notFoundHint}>请返回浏览器窗口列表选择其他环境。</p>
            <Button variant="primary" onClick={() => navigate("/windows")}>
              返回浏览器窗口
            </Button>
          </div>
        </Card>
      </Page>
    );
  }

  const runtime = windowStatuses[editingWindow.id];
  const isRunning = runtime?.status === "running";

  const handleSave = async () => {
    setSavedFeedback(null);
    const ok = await form.submitUpdate();
    if (ok) {
      setSavedFeedback("环境设置已保存");
    }
  };

  const handleLaunchOrFocus = async () => {
    setActionBusy(true);
    setActionFeedback(null);
    try {
      const next = await api.launchWindow(editingWindow.id);
      putWindowStatus(next);
      setActionFeedback({
        error: false,
        text: isRunning
          ? `已尝试将「${editingWindow.profile.name}」窗口置前。`
          : `已启动「${editingWindow.profile.name}」（PID ${next.pid ?? "—"}）。`,
      });
    } catch (error) {
      setActionFeedback({ error: true, text: `打开窗口失败：${errorMessage(error)}` });
    } finally {
      setActionBusy(false);
    }
  };

  const handleStop = async () => {
    setActionBusy(true);
    setActionFeedback(null);
    try {
      const next = await api.stopWindow(editingWindow.id);
      putWindowStatus(next);
      setActionFeedback({ error: false, text: `已停止「${editingWindow.profile.name}」浏览器进程。` });
    } catch (error) {
      setActionFeedback({ error: true, text: `停止失败：${errorMessage(error)}` });
    } finally {
      setActionBusy(false);
    }
  };

  const handleOpenProfileDir = async () => {
    setActionFeedback(null);
    try {
      await api.openWindowProfileDir(editingWindow.id);
      if (!isTauri) {
        setActionFeedback({ error: false, text: `预览模式占位路径：${runtime?.profileDir ?? editingWindow.profileKey}` });
      }
    } catch (error) {
      setActionFeedback({ error: true, text: `打开目录失败：${errorMessage(error)}` });
    }
  };

  const handleDelete = async () => {
    setDeleting(true);
    setDeleteError(null);
    try {
      const next = await api.deleteWindow(editingWindow.id, removeProfileData);
      setSnapshot(next);
      void refreshWindowStatuses();
      setDeleteOpen(false);
      navigate("/windows");
    } catch (error) {
      setDeleteError(errorMessage(error));
    } finally {
      setDeleting(false);
    }
  };

  return (
    <Page
      crumbs={[
        { label: "个人工作区", to: "/workspace" },
        { label: "浏览器窗口", to: "/windows" },
        { label: `${editingWindow.profile.name} · 环境设置` },
      ]}
      title={editingWindow.profile.name}
      subtitle={`${editingWindow.code} · 管理独立浏览器配置、代理出口与本机 Profile 目录。`}
      actions={
        <div className={styles.headerActions}>
          <Button
            variant="secondary"
            icon={<Activity size={15} strokeWidth={1.8} />}
            onClick={() => navigate(`/windows/${encodeURIComponent(editingWindow.id)}/check`)}
          >
            环境检测
          </Button>
          {isRunning && (
            <Button
              variant="secondary"
              icon={<Square size={14} strokeWidth={2} />}
              disabled={actionBusy}
              onClick={() => void handleStop()}
            >
              停止窗口
            </Button>
          )}
          <Button variant="primary" loading={actionBusy} onClick={() => void handleLaunchOrFocus()}>
            {isRunning ? "查看浏览器" : "打开浏览器"}
          </Button>
        </div>
      }
      footer={{
        divider: true,
        note: form.submitError ? (
          <InlineNote tone="danger">{form.submitError}</InlineNote>
        ) : savedFeedback && !form.dirty ? (
          <InlineNote tone="success">{savedFeedback}</InlineNote>
        ) : form.dirty ? (
          <InlineNote tone="accent">存在未保存的修改。</InlineNote>
        ) : (
          "修改代理或环境配置后，已绑定账号会同步更新。"
        ),
        actions: (
          <>
            <Button onClick={() => navigate("/windows")} disabled={form.submitting}>
              返回列表
            </Button>
            <Button
              type="submit"
              form="window-settings-form"
              variant="primary"
              loading={form.submitting}
              disabled={!form.dirty}
            >
              保存设置
            </Button>
          </>
        ),
      }}
    >
      {isRunning && (
        <InlineNote tone="accent" className={styles.runningNote}>
          {runtime?.proxyRestartRequired
            ? `窗口当前正在运行（PID ${runtime.pid ?? "—"}），仍使用启动时的代理：${runtime.activeProxyLabel ?? "旧配置"}。停止并重新打开窗口后将切换为已保存的新代理。`
            : `窗口当前正在运行（PID ${runtime?.pid ?? "—"}）。修改代理出口、User-Agent 或启动网页后，需停止并重新打开窗口生效。`}
        </InlineNote>
      )}

      {actionFeedback && (
        <div role={actionFeedback.error ? "alert" : "status"} className={styles.runningNote}>
          <InlineNote tone={actionFeedback.error ? "danger" : "success"}>{actionFeedback.text}</InlineNote>
        </div>
      )}

      <form
        id="window-settings-form"
        className={styles.stage}
        onSubmit={(e) => {
          e.preventDefault();
          void handleSave();
        }}
        noValidate
      >
        <WindowMetaCard
          title="环境归属与数据目录"
          description="调整所属分组与 Claude 账号绑定关系，并可查看本机独立 Profile 存储位置。"
          code={editingWindow.code}
          group={form.group}
          onGroupChange={form.setGroup}
          groupError={form.groupError}
          existingGroups={existingGroups}
          groupCounts={groupCounts}
          accountId={form.accountId}
          onAccountIdChange={form.setAccountId}
          accountOptions={form.accountOptions}
          accountError={form.accountError}
          profileDir={runtime?.profileDir}
          profileSizeBytes={runtime?.profileSizeBytes}
          profileExists={runtime?.profileExists}
          onOpenProfileDir={() => void handleOpenProfileDir()}
        />

        <div className={addAccountStyles.windowGrid}>
          <WindowProxyPanel
            flow={form}
            activeLocalSocks5Url={!form.dirty && !runtime?.proxyRestartRequired ? runtime?.localSocks5Url : null}
          />
          <BasicSettingsPanel flow={form} />
        </div>

        <Card className={styles.dangerCard}>
          <div className={styles.dangerText}>
            <h2 className={styles.dangerTitle}>删除环境</h2>
            <p className={styles.dangerDesc}>
              移除此浏览器窗口配置；若已关联账号，仅解除账号的窗口绑定，不会删除账号本身与 Claude CLI 运行时数据。
            </p>
          </div>
          <Button
            variant="danger"
            icon={<Trash2 size={15} strokeWidth={1.8} />}
            onClick={() => {
              setDeleteError(null);
              setRemoveProfileData(false);
              setDeleteOpen(true);
            }}
          >
            删除环境
          </Button>
        </Card>
      </form>

      <Dialog
        open={deleteOpen}
        onOpenChange={setDeleteOpen}
        title={`删除「${editingWindow.profile.name}」？`}
        description="删除后无法恢复该窗口的环境配置。"
        footer={
          <>
            <Button variant="secondary" autoFocus onClick={() => setDeleteOpen(false)} disabled={deleting}>
              取消
            </Button>
            {isRunning && (
              <Button variant="secondary" loading={actionBusy} onClick={() => void handleStop()}>
                先停止浏览器
              </Button>
            )}
            <Button variant="danger" loading={deleting} disabled={isRunning} onClick={() => void handleDelete()}>
              确认删除
            </Button>
          </>
        }
      >
        <div className={styles.dialogBody}>
          {isRunning && (
            <InlineNote tone="danger">该浏览器窗口仍在运行，请先停止浏览器后再执行删除。</InlineNote>
          )}
          <div className={styles.dialogToggle}>
            <div className={styles.dialogToggleText}>
              <span className={styles.dialogToggleTitle}>同时删除本机浏览器 Profile 数据</span>
              <span className={styles.dialogToggleHint}>清理该窗口保存的 Cookie、本地存储与缓存目录</span>
            </div>
            <Toggle
              checked={removeProfileData}
              onChange={setRemoveProfileData}
              aria-label="同时删除本机浏览器 Profile 数据"
            />
          </div>
          {deleteError && <InlineNote tone="danger">{deleteError}</InlineNote>}
        </div>
      </Dialog>
    </Page>
  );
}
