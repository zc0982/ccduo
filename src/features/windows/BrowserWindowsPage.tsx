import { useEffect, useMemo, useState } from "react";
import { Activity, PanelsTopLeft, Plus, RefreshCw, Search, ShieldCheck, Square } from "lucide-react";
import { useNavigate } from "react-router-dom";
import { Page } from "@/components/layout/Page";
import { Badge, Button, InlineNote, Spinner, TextInput, Tooltip } from "@/components/ui";
import { api, errorMessage, isTauri } from "@/lib/api";
import { cx } from "@/lib/cx";
import { ENGINE_LABEL } from "@/lib/defaults";
import { useAppData } from "@/lib/store";
import type { BrowserWindow } from "@/lib/types";
import { collectWindowGroups, DEFAULT_WINDOW_GROUP, formatBytes, formatExitRegion, formatProxySummary } from "./windowUtils";
import styles from "./BrowserWindowsPage.module.css";

/** 07 · 浏览器窗口首页 */
export function BrowserWindowsPage() {
  const navigate = useNavigate();
  const { snapshot, loadError, windowStatuses, refresh, refreshWindowStatuses, putWindowStatus } = useAppData();
  const [selectedGroup, setSelectedGroup] = useState<string>("__all__");
  const [query, setQuery] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [refreshingStatus, setRefreshingStatus] = useState(false);
  const [feedback, setFeedback] = useState<{ error: boolean; text: string } | null>(null);

  useEffect(() => {
    void refreshWindowStatuses();
    const onFocus = () => void refreshWindowStatuses();
    window.addEventListener("focus", onFocus);
    const timer = window.setInterval(() => {
      void refreshWindowStatuses();
    }, 5000);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.clearInterval(timer);
    };
  }, [refreshWindowStatuses]);

  const windows = snapshot?.windows ?? [];
  const proxies = snapshot?.proxies ?? [];
  const accountsById = useMemo(
    () => new Map((snapshot?.accounts ?? []).map((acc) => [acc.id, acc])),
    [snapshot?.accounts],
  );

  const groups = useMemo(() => collectWindowGroups(windows), [windows]);
  const groupCounts = useMemo(() => {
    const map = new Map<string, number>();
    for (const w of windows) {
      const g = w.group.trim() || DEFAULT_WINDOW_GROUP;
      map.set(g, (map.get(g) ?? 0) + 1);
    }
    return map;
  }, [windows]);

  useEffect(() => {
    if (selectedGroup !== "__all__" && !groups.includes(selectedGroup)) {
      setSelectedGroup("__all__");
    }
  }, [groups, selectedGroup]);

  const filteredWindows = useMemo(() => {
    const q = query.trim().toLowerCase();
    return windows.filter((w) => {
      const g = w.group.trim() || DEFAULT_WINDOW_GROUP;
      if (selectedGroup !== "__all__" && g !== selectedGroup) return false;
      if (!q) return true;
      const accountName = w.accountId ? accountsById.get(w.accountId)?.name ?? "" : "";
      const proxySummary = formatProxySummary(w.proxy, proxies);
      return (
        w.profile.name.toLowerCase().includes(q) ||
        w.code.toLowerCase().includes(q) ||
        g.toLowerCase().includes(q) ||
        accountName.toLowerCase().includes(q) ||
        proxySummary.name.toLowerCase().includes(q) ||
        proxySummary.detail.toLowerCase().includes(q)
      );
    });
  }, [accountsById, proxies, query, selectedGroup, windows]);

  const runningCount = windows.filter((w) => windowStatuses[w.id]?.status === "running").length;
  const stoppedCount = windows.length - runningCount;
  const loading = !snapshot && !loadError;
  const failed = Boolean(loadError && !snapshot);

  const handleRefresh = async () => {
    setRefreshingStatus(true);
    setFeedback(null);
    try {
      await refreshWindowStatuses();
    } finally {
      setRefreshingStatus(false);
    }
  };

  const handleOpenOrFocus = async (win: BrowserWindow) => {
    const wasRunning = windowStatuses[win.id]?.status === "running";
    setBusyId(win.id);
    setFeedback(null);
    try {
      const nextStatus = await api.launchWindow(win.id);
      putWindowStatus(nextStatus);
      setFeedback({
        error: false,
        text: wasRunning
          ? `已尝试将「${win.profile.name}」窗口置前。`
          : `已启动「${win.profile.name}」（PID ${nextStatus.pid ?? "—"}）。`,
      });
    } catch (error) {
      setFeedback({ error: true, text: `打开「${win.profile.name}」失败：${errorMessage(error)}` });
    } finally {
      setBusyId(null);
    }
  };

  const handleStop = async (win: BrowserWindow) => {
    setBusyId(win.id);
    setFeedback(null);
    try {
      const nextStatus = await api.stopWindow(win.id);
      putWindowStatus(nextStatus);
      setFeedback({ error: false, text: `已停止「${win.profile.name}」浏览器进程。` });
    } catch (error) {
      setFeedback({ error: true, text: `停止「${win.profile.name}」失败：${errorMessage(error)}` });
    } finally {
      setBusyId(null);
    }
  };

  return (
    <Page
      crumbs={[{ label: "个人工作区", to: "/workspace" }, { label: "浏览器窗口" }]}
      title="浏览器窗口"
      subtitle="每个窗口保存独立的浏览器 Profile、代理出口与指纹策略，可单独使用或绑定到账号。"
      className={styles.page}
      actions={
        <div className={styles.headerActions}>
          <Button
            variant="secondary"
            icon={<RefreshCw size={15} strokeWidth={1.9} />}
            loading={refreshingStatus}
            onClick={() => void handleRefresh()}
          >
            刷新状态
          </Button>
          <Button
            variant="primary"
            icon={<Plus strokeWidth={2} />}
            className={styles.createButton}
            onClick={() => navigate("/windows/new")}
          >
            新建环境
          </Button>
        </div>
      }
      footer={{
        note: isTauri
          ? "窗口配置与隔离 Profile 保存在本机应用数据目录，打开或停止窗口不会切换当前 Claude 账号。"
          : "浏览器预览模式使用内置演示数据（支持新建、修改、启停与模拟实测）。",
        actions: <span className={styles.pageNumber}>CCDuo&nbsp; / &nbsp;07</span>,
      }}
    >
      <section className={styles.summary} aria-label="环境概览" aria-busy={loading}>
        <div className={styles.counts}>
          <span>{loading || failed ? "—" : windows.length} 个环境</span>
          <span className={styles.summaryDivider} aria-hidden />
          <span className={styles.running}>{loading || failed ? "—" : runningCount} 个运行中</span>
          <span className={styles.muted}>{loading || failed ? "—" : stoppedCount} 个已停止</span>
        </div>
        <span className={styles.isolation}>
          <ShieldCheck size={17} strokeWidth={1.7} aria-hidden />
          独立 Profile · 配置本机保存
        </span>
      </section>

      {windows.length > 0 && (
        <search className={styles.toolbar} aria-label="筛选浏览器窗口">
          <div className={styles.groupPills} role="group" aria-label="按分组筛选">
            <button
              type="button"
              className={cx(styles.groupPill, selectedGroup === "__all__" && styles.groupPillActive)}
              aria-pressed={selectedGroup === "__all__"}
              onClick={() => setSelectedGroup("__all__")}
            >
              全部 <span className={styles.groupCount}>{windows.length}</span>
            </button>
            {groups.map((g) => (
              <button
                key={g}
                type="button"
                className={cx(styles.groupPill, selectedGroup === g && styles.groupPillActive)}
                aria-pressed={selectedGroup === g}
                onClick={() => setSelectedGroup(g)}
              >
                {g} <span className={styles.groupCount}>{groupCounts.get(g) ?? 0}</span>
              </button>
            ))}
          </div>

          <div className={styles.searchWrap}>
            <Search size={15} strokeWidth={1.8} className={styles.searchIcon} aria-hidden />
            <TextInput
              type="search"
              aria-label="筛选浏览器窗口"
              placeholder="搜索窗口名称、编号、账号或代理"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              className={styles.searchInput}
            />
          </div>
        </search>
      )}

      {feedback && (
        <div role={feedback.error ? "alert" : "status"} className={styles.feedback}>
          <InlineNote tone={feedback.error ? "danger" : "success"}>{feedback.text}</InlineNote>
        </div>
      )}

      <div className={styles.tableScroll} tabIndex={0} role="region" aria-label="浏览器窗口列表">
        <table className={styles.table}>
          <caption className="visually-hidden">浏览器窗口列表</caption>
          <colgroup>
            <col className={styles.windowColumn} />
            <col className={styles.proxyColumn} />
            <col className={styles.regionColumn} />
            <col className={styles.statusColumn} />
            <col className={styles.actionColumn} />
          </colgroup>
          <thead>
            <tr>
              {["浏览器窗口", "代理配置", "出口区域", "状态"].map((label) => (
                <th key={label} scope="col">
                  {label}
                </th>
              ))}
              <th scope="col" className={styles.actionHead}>
                操作
              </th>
            </tr>
          </thead>
          <tbody>
            {loading ? (
              <tr>
                <td colSpan={5} className={styles.placeholder}>
                  <Spinner label="正在读取浏览器窗口" />
                </td>
              </tr>
            ) : failed ? (
              <tr>
                <td colSpan={5} className={styles.placeholder}>
                  <div className={styles.empty} role="alert">
                    <p>读取浏览器窗口失败：{loadError}</p>
                    <Button size="sm" onClick={() => void refresh()}>
                      重试
                    </Button>
                  </div>
                </td>
              </tr>
            ) : windows.length === 0 ? (
              <tr>
                <td colSpan={5} className={styles.placeholder}>
                  <div className={styles.empty}>
                    <PanelsTopLeft size={28} strokeWidth={1.6} aria-hidden />
                    <p>还没有浏览器窗口</p>
                    <span>可以新建独立浏览器环境，或在添加账号时关联窗口。</span>
                    <div className={styles.emptyActions}>
                      <Button variant="primary" size="sm" onClick={() => navigate("/windows/new")}>
                        新建环境
                      </Button>
                      <Button variant="secondary" size="sm" onClick={() => navigate("/accounts/new")}>
                        添加账号
                      </Button>
                    </div>
                  </div>
                </td>
              </tr>
            ) : filteredWindows.length === 0 ? (
              <tr>
                <td colSpan={5} className={styles.placeholder}>
                  <div className={styles.empty}>
                    <p>没有匹配的浏览器窗口</p>
                    <span>请调整分组或关键词筛选条件。</span>
                    <div className={styles.emptyActions}>
                      <Button
                        size="sm"
                        onClick={() => {
                          setSelectedGroup("__all__");
                          setQuery("");
                        }}
                      >
                        清空筛选
                      </Button>
                    </div>
                  </div>
                </td>
              </tr>
            ) : (
              filteredWindows.map((win) => {
                const rt = windowStatuses[win.id];
                const isRunning = rt?.status === "running";
                const proxySummary = formatProxySummary(win.proxy, proxies);
                const regionInfo = formatExitRegion(win.lastCheck, win.proxy);
                const linkedAccount = win.accountId ? accountsById.get(win.accountId) : null;
                const groupName = win.group.trim() || DEFAULT_WINDOW_GROUP;
                const metaLine = [
                  win.code || "ENV",
                  ENGINE_LABEL[win.profile.engine],
                  linkedAccount ? `账号：${linkedAccount.name}` : "独立环境",
                ].join(" · ");

                return (
                  <tr key={win.id}>
                    <th scope="row">
                      <div className={styles.window}>
                        <span className={cx(styles.windowIcon, isRunning && styles.activeIcon)}>
                          <PanelsTopLeft size={20} strokeWidth={1.6} aria-hidden />
                        </span>
                        <div className={styles.windowText}>
                          <div className={styles.windowTitleRow}>
                            <span className={styles.windowName} title={win.profile.name}>
                              {win.profile.name}
                            </span>
                            <span className={styles.groupTag}>{groupName}</span>
                          </div>
                          <span className={styles.detail} title={metaLine}>
                            {metaLine}
                          </span>
                        </div>
                      </div>
                    </th>
                    <td>
                      <div className={styles.cellText}>
                        <span title={proxySummary.name}>{proxySummary.name}</span>
                        <span className={styles.detail} title={rt?.localSocks5Url ?? proxySummary.detail}>
                          {rt?.proxyRestartRequired
                            ? `需重启生效 · ${proxySummary.detail}`
                            : rt?.localSocks5Url
                              ? `${proxySummary.detail} · ${rt.localSocks5Url}`
                              : proxySummary.detail}
                        </span>
                      </div>
                    </td>
                    <td>
                      <button
                        type="button"
                        className={styles.regionLink}
                        onClick={() => navigate(`/windows/${encodeURIComponent(win.id)}/check`)}
                        title="查看或重新实测出口环境"
                      >
                        <span className={cx(styles.regionPrimary, regionInfo.tone === "error" && styles.regionError)}>
                          {regionInfo.primary}
                        </span>
                        <span className={styles.detail}>{regionInfo.secondary}</span>
                      </button>
                    </td>
                    <td>
                      <div className={styles.statusCell}>
                        <Badge tone={isRunning ? "success" : "neutral"}>
                          {isRunning ? "运行中" : "已停止"}
                        </Badge>
                        <span className={styles.detail}>
                          {isRunning && rt?.pid
                            ? `PID ${rt.pid}`
                            : rt?.profileExists
                              ? formatBytes(rt.profileSizeBytes)
                              : "尚未初始化"}
                        </span>
                      </div>
                    </td>
                    <td>
                      <div className={styles.rowActions}>
                        <Tooltip content="检测出口与浏览器环境" side="top">
                          <Button
                            size="sm"
                            variant="ghost"
                            iconOnly
                            icon={<Activity size={15} strokeWidth={1.8} />}
                            aria-label={`检测 ${win.profile.name}`}
                            onClick={() => navigate(`/windows/${encodeURIComponent(win.id)}/check`)}
                          />
                        </Tooltip>
                        <Button
                          size="sm"
                          variant="secondary"
                          aria-label={`设置 ${win.profile.name}`}
                          onClick={() => navigate(`/windows/${encodeURIComponent(win.id)}/settings`)}
                        >
                          设置
                        </Button>
                        <Button
                          size="sm"
                          variant={isRunning ? "primary" : "secondary"}
                          className={styles.openButton}
                          loading={busyId === win.id}
                          disabled={busyId !== null}
                          onClick={() => void handleOpenOrFocus(win)}
                        >
                          {isRunning ? "查看窗口" : "打开浏览器"}
                        </Button>
                        {isRunning ? (
                          <Tooltip content="停止浏览器进程" side="top">
                            <Button
                              size="sm"
                              variant="ghost"
                              iconOnly
                              icon={<Square size={14} strokeWidth={2} />}
                              aria-label={`停止 ${win.profile.name}`}
                              disabled={busyId !== null}
                              onClick={() => void handleStop(win)}
                            />
                          </Tooltip>
                        ) : (
                          <span className={styles.stopSpacer} aria-hidden />
                        )}
                      </div>
                    </td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>

      <InlineNote className={styles.note} icon={<ShieldCheck size={18} strokeWidth={1.7} aria-hidden />}>
        每个窗口拥有独立磁盘 Profile 与代理参数。若需修改运行中窗口的代理或 User-Agent，请先停止窗口再重新打开。
      </InlineNote>
    </Page>
  );
}
