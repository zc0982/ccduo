import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Clock,
  Copy,
  Cpu,
  FolderOpen,
  Globe,
  Languages,
  Network,
  PanelsTopLeft,
  RefreshCw,
  Settings,
  ShieldAlert,
  ShieldCheck,
  Square,
} from "lucide-react";
import { useNavigate, useParams } from "react-router-dom";
import { Page } from "@/components/layout/Page";
import { Badge, Button, Card, CardHeader, DescriptionList, IconTile, InlineNote, Spinner } from "@/components/ui";
import { api, errorMessage, isTauri } from "@/lib/api";
import { cx } from "@/lib/cx";
import { ENGINE_LABEL, OS_LABEL } from "@/lib/defaults";
import { useAppData } from "@/lib/store";
import {
  DEFAULT_WINDOW_GROUP,
  formatBytes,
  formatExitRegion,
  formatProxySummary,
  formatTimestamp,
  hasCustomProxyAuth,
} from "./windowUtils";
import styles from "./WindowCheckPage.module.css";

const GEO_PROMPT_LABEL = { ask: "询问", allow: "允许", block: "禁止" } as const;

/** 09 · 浏览器窗口检测 */
export function WindowCheckPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const { snapshot, loadError, windowStatuses, putWindowStatus, putWindowCheck, refreshWindowStatuses } = useAppData();

  const windows = snapshot?.windows ?? [];
  const proxies = snapshot?.proxies ?? [];
  const win = useMemo(() => (id ? windows.find((w) => w.id === id) ?? null : null), [id, windows]);
  const linkedAccount = useMemo(
    () => (win?.accountId ? snapshot?.accounts.find((a) => a.id === win.accountId) ?? null : null),
    [snapshot?.accounts, win?.accountId],
  );

  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [launchBusy, setLaunchBusy] = useState(false);
  const [actionFeedback, setActionFeedback] = useState<{ error: boolean; text: string } | null>(null);
  const [copiedBridge, setCopiedBridge] = useState(false);
  const checkSeqRef = useRef(0);
  const autoCheckedIdRef = useRef<string | null>(null);
  const proxyKeyRef = useRef("");
  proxyKeyRef.current = win ? JSON.stringify(win.proxy) : "";

  const runCheck = useCallback(
    async (targetId: string) => {
      const seq = ++checkSeqRef.current;
      const expectedProxyKey = proxyKeyRef.current;
      setChecking(true);
      setCheckError(null);
      try {
        const report = await api.checkWindow(targetId);
        if (seq !== checkSeqRef.current || proxyKeyRef.current !== expectedProxyKey) return;
        putWindowStatus(report.runtime);
        putWindowCheck(targetId, report.exitCheck);
      } catch (error) {
        if (seq !== checkSeqRef.current || proxyKeyRef.current !== expectedProxyKey) return;
        setCheckError(errorMessage(error));
      } finally {
        if (seq === checkSeqRef.current) {
          setChecking(false);
        }
      }
    },
    [putWindowCheck, putWindowStatus],
  );

  useEffect(() => {
    setCheckError(null);
    setActionFeedback(null);
    void refreshWindowStatuses();
  }, [id, refreshWindowStatuses]);

  useEffect(() => {
    if (!win) return;
    if (!win.lastCheck && autoCheckedIdRef.current !== win.id) {
      autoCheckedIdRef.current = win.id;
      void runCheck(win.id);
    }
  }, [runCheck, win]);

  if (!snapshot && !loadError) {
    return (
      <Page
        crumbs={[{ label: "个人工作区", to: "/workspace" }, { label: "浏览器窗口", to: "/windows" }, { label: "环境检测" }]}
        title="环境检测"
        subtitle="正在读取窗口信息…"
      >
        <Card className={styles.notFoundCard}>
          <Spinner label="正在读取浏览器窗口" />
        </Card>
      </Page>
    );
  }

  if (!win) {
    return (
      <Page
        crumbs={[{ label: "个人工作区", to: "/workspace" }, { label: "浏览器窗口", to: "/windows" }, { label: "环境检测" }]}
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

  const runtime = windowStatuses[win.id];
  const isRunning = runtime?.status === "running";
  const lastCheck = win.lastCheck;
  const proxySummary = formatProxySummary(win.proxy, proxies);
  const regionInfo = formatExitRegion(lastCheck, win.proxy);
  const engineReady = runtime ? runtime.browserInstalled : true;
  const auditItems = runtime?.audit ?? [];
  const auditHasFail = auditItems.some((item) => item.status === "fail");
  const auditPassCount = auditItems.filter((item) => item.status === "pass").length;

  const badgeTone = checking
    ? "accent"
    : !lastCheck
      ? "neutral"
      : lastCheck.ok && engineReady && !auditHasFail
        ? "success"
        : "danger";
  const badgeText = checking
    ? "检测中…"
    : !lastCheck
      ? "尚未检测"
      : lastCheck.ok && engineReady && !auditHasFail
        ? "环境就绪"
        : "需要处理";

  const handleLaunchOrFocus = async () => {
    setLaunchBusy(true);
    setActionFeedback(null);
    try {
      const next = await api.launchWindow(win.id);
      putWindowStatus(next);
      setActionFeedback({
        error: false,
        text: isRunning
          ? `已尝试将「${win.profile.name}」窗口置前。`
          : `已启动「${win.profile.name}」（PID ${next.pid ?? "—"}）。`,
      });
    } catch (error) {
      setActionFeedback({ error: true, text: `打开浏览器失败：${errorMessage(error)}` });
    } finally {
      setLaunchBusy(false);
    }
  };

  const handleStop = async () => {
    setLaunchBusy(true);
    setActionFeedback(null);
    try {
      const next = await api.stopWindow(win.id);
      putWindowStatus(next);
      setActionFeedback({ error: false, text: `已停止「${win.profile.name}」浏览器进程。` });
    } catch (error) {
      setActionFeedback({ error: true, text: `停止浏览器失败：${errorMessage(error)}` });
    } finally {
      setLaunchBusy(false);
    }
  };

  const handleOpenProfileDir = async () => {
    setActionFeedback(null);
    try {
      await api.openWindowProfileDir(win.id);
      if (!isTauri) {
        setActionFeedback({ error: false, text: `预览模式占位路径：${runtime?.profileDir ?? win.profileKey}` });
      }
    } catch (error) {
      setActionFeedback({ error: true, text: `打开目录失败：${errorMessage(error)}` });
    }
  };

  const handleCopyBridge = async () => {
    if (!runtime?.localSocks5Url) return;
    try {
      await navigator.clipboard.writeText(runtime.localSocks5Url);
      setCopiedBridge(true);
      window.setTimeout(() => setCopiedBridge(false), 1800);
    } catch {
      setCopiedBridge(false);
    }
  };

  return (
    <Page
      crumbs={[
        { label: "个人工作区", to: "/workspace" },
        { label: "浏览器窗口", to: "/windows" },
        { label: `${win.profile.name} · 环境检测` },
      ]}
      title={`${win.profile.name} · 环境检测`}
      subtitle="检查代理连接、出口地区与隐私防泄露保护，确认这个浏览器窗口是否可直接安全使用。"
      actions={
        <div className={styles.headerActions}>
          <Button
            variant="secondary"
            icon={<Settings size={15} strokeWidth={1.8} />}
            onClick={() => navigate(`/windows/${encodeURIComponent(win.id)}/settings`)}
          >
            环境设置
          </Button>
          <Button
            variant="primary"
            icon={<RefreshCw size={15} strokeWidth={1.9} />}
            loading={checking}
            onClick={() => void runCheck(win.id)}
          >
            重新检测
          </Button>
        </div>
      }
      footer={{
        divider: true,
        note: lastCheck
          ? `最近实测时间：${formatTimestamp(lastCheck.checkedAt)}`
          : "正在等待首次实测结果…",
        actions: (
          <>
            <Button onClick={() => navigate("/windows")}>返回浏览器窗口</Button>
            <Button variant="secondary" onClick={() => navigate(`/windows/${encodeURIComponent(win.id)}/settings`)}>
              调整环境设置
            </Button>
            {isRunning && (
              <Button
                variant="secondary"
                icon={<Square size={14} strokeWidth={2} />}
                disabled={launchBusy}
                onClick={() => void handleStop()}
              >
                停止窗口
              </Button>
            )}
            <Button variant="primary" loading={launchBusy} onClick={() => void handleLaunchOrFocus()}>
              {isRunning ? "查看浏览器" : "打开浏览器"}
            </Button>
          </>
        ),
      }}
    >
      {checkError && (
        <div role="alert" className={styles.feedback}>
          <InlineNote tone="danger">环境检测执行失败：{checkError}</InlineNote>
        </div>
      )}

      {actionFeedback && (
        <div role={actionFeedback.error ? "alert" : "status"} className={styles.feedback}>
          <InlineNote tone={actionFeedback.error ? "danger" : "success"}>{actionFeedback.text}</InlineNote>
        </div>
      )}

      <div className={styles.stage}>
        <Card accent={lastCheck?.ok ?? false} className={styles.heroCard}>
          <div className={styles.heroTop}>
            <div className={styles.heroIdentity}>
              <IconTile size={56} tone={isRunning ? "accent" : "neutral"}>
                <PanelsTopLeft size={24} strokeWidth={1.7} />
              </IconTile>
              <div className={styles.heroText}>
                <div className={styles.heroTitleRow}>
                  <h2 className={styles.heroTitle}>{win.profile.name}</h2>
                  <Badge tone={badgeTone}>{badgeText}</Badge>
                  <Badge tone={isRunning ? "success" : "neutral"}>{isRunning ? "进程运行中" : "已停止"}</Badge>
                </div>
                <p className={styles.heroMeta}>
                  {win.code} · 分组：{win.group || DEFAULT_WINDOW_GROUP} · {linkedAccount ? `关联账号：${linkedAccount.name}` : "独立浏览器环境"}
                </p>
              </div>
            </div>
          </div>

          <div className={styles.metricGrid}>
            <div className={styles.metricCard}>
              <span className={styles.metricLabel}>
                <Globe size={14} strokeWidth={1.8} aria-hidden />
                出口 IP 与地域
              </span>
              <span className={cx(styles.metricValue, regionInfo.tone === "error" && styles.metricError)}>
                {checking ? "检测中…" : regionInfo.primary}
              </span>
              <span className={styles.metricSub} title={regionInfo.secondary}>
                {lastCheck?.exitIp ? lastCheck.exitIp : regionInfo.secondary}
              </span>
            </div>

            <div className={styles.metricCard}>
              <span className={styles.metricLabel}>
                <Network size={14} strokeWidth={1.8} aria-hidden />
                代理通道与延迟
              </span>
              <span className={styles.metricValue}>{proxySummary.name}</span>
              <span className={styles.metricSub}>
                {lastCheck?.ok && lastCheck.latencyMs != null
                  ? `${proxySummary.detail} · ${lastCheck.latencyMs} ms`
                  : proxySummary.detail}
              </span>
            </div>

            <div className={styles.metricCard}>
              <span className={styles.metricLabel}>
                <Clock size={14} strokeWidth={1.8} aria-hidden />
                出口时区
              </span>
              <span className={styles.metricValue}>
                {lastCheck?.timezone || (win.proxy.mode === "system" ? "跟随本机" : "未获取")}
              </span>
              <span className={styles.metricSub}>
                {win.profile.timezone === "ip" ? "自动跟随代理所在地区" : "使用自定义或本机时区"}
              </span>
            </div>

            <div className={styles.metricCard}>
              <span className={styles.metricLabel}>
                <Cpu size={14} strokeWidth={1.8} aria-hidden />
                浏览器内核与进程
              </span>
              <span className={cx(styles.metricValue, runtime && !runtime.browserInstalled && styles.metricError)}>
                {ENGINE_LABEL[win.profile.engine]} · {runtime ? (runtime.browserInstalled ? "已安装" : "未找到") : "检查中"}
              </span>
              <span className={styles.metricSub} title={runtime?.browserPath ?? undefined}>
                {isRunning && runtime?.pid ? `运行中 · PID ${runtime.pid}` : runtime?.browserPath || "请确认本机已安装对应内核"}
              </span>
            </div>
          </div>

          {runtime?.proxyRestartRequired && (
            <InlineNote tone="accent" size="micro">
              当前运行中进程仍使用：{runtime.activeProxyLabel ?? "旧代理配置"}；停止并重新打开窗口后生效新配置（{proxySummary.name} · {proxySummary.detail}）。
            </InlineNote>
          )}

          {runtime?.localSocks5Url && (
            <InlineNote tone="muted" size="micro">
              <span>
                SS 本地桥接已激活{!isTauri ? "（预览模拟）" : ""}：
                <span className="mono">{runtime.localSocks5Url}</span>（仅本机 127.0.0.1 可达，CCDuo 运行期间有效）。
              </span>{" "}
              <Button
                size="sm"
                variant="ghost"
                icon={copiedBridge ? <Check size={13} strokeWidth={2} /> : <Copy size={13} strokeWidth={2} />}
                onClick={() => void handleCopyBridge()}
              >
                {copiedBridge ? "已复制本地 SOCKS5" : "复制本地 SOCKS5"}
              </Button>
            </InlineNote>
          )}

          {hasCustomProxyAuth(win.proxy) && (
            <InlineNote tone="muted" size="micro">
              提示：当前自定义代理设置了用户名/密码，Chromium / Firefox 原生启动参数不内嵌账号密码，首次访问时可能弹窗请求认证或需配合本地桥接使用。
            </InlineNote>
          )}
        </Card>

        {auditItems.length > 0 && (
          <Card className={styles.auditCard} aria-label="隐私与一致性检查">
            <CardHeader
              title="隐私与一致性检查"
              description="确认窗口的地区、真实 IP 保护和网络出口是否正常"
              aside={
                <Badge tone={auditHasFail ? "danger" : auditPassCount === auditItems.length ? "success" : "accent"}>
                  {auditHasFail
                    ? "发现异常项"
                    : auditPassCount === auditItems.length
                      ? `${auditPassCount}/${auditItems.length} 全部通过`
                      : `${auditPassCount}/${auditItems.length} 已通过`}
                </Badge>
              }
            />
            <div className={styles.auditGrid}>
              {auditItems.map((item) => {
                const statusBadgeTone =
                  item.status === "pass" ? "success" : item.status === "warn" ? "accent" : "danger";
                const statusLabel =
                  item.status === "pass" ? "已通过" : item.status === "warn" ? "需注意" : "存在风险";
                const ItemIcon =
                  item.key === "timezone_language"
                    ? Languages
                    : item.key === "webrtc"
                      ? item.status === "fail"
                        ? ShieldAlert
                        : ShieldCheck
                      : item.status === "fail"
                        ? ShieldAlert
                        : Network;
                const StatusIcon =
                  item.status === "pass"
                    ? CheckCircle2
                    : item.status === "warn"
                      ? AlertTriangle
                      : ShieldAlert;

                return (
                  <div
                    key={item.key}
                    className={cx(
                      styles.auditItem,
                      item.status === "pass" && styles.auditItemPass,
                      item.status === "warn" && styles.auditItemWarn,
                      item.status === "fail" && styles.auditItemFail,
                    )}
                  >
                    <div className={styles.auditItemHead}>
                      <span className={styles.auditItemTitle}>
                        <ItemIcon size={15} strokeWidth={1.8} aria-hidden />
                        {item.title}
                      </span>
                      <Badge tone={statusBadgeTone}>
                        <StatusIcon size={12} strokeWidth={2} aria-hidden />
                        {statusLabel}
                      </Badge>
                    </div>
                    <p className={styles.auditItemSummary}>{item.summary}</p>
                    <p className={styles.auditItemDetail}>{item.detail}</p>
                  </div>
                );
              })}
            </div>
          </Card>
        )}

        <div className={styles.detailGrid}>
          <Card className={styles.detailCard}>
            <CardHeader title="浏览器配置摘要" description="启动参数与指纹匹配策略" />
            <DescriptionList
              labelWidth={104}
              gap={16}
              items={[
                { label: "模拟系统", value: `${OS_LABEL[win.profile.os]} (${win.profile.osVersion})` },
                { label: "浏览器内核", value: ENGINE_LABEL[win.profile.engine] },
                { label: "浏览器特征", value: win.profile.userAgent ? "已自定义浏览器标识" : `使用本机 ${ENGINE_LABEL[win.profile.engine]} 原生特征` },
                { label: "浏览器标识", value: win.profile.userAgent || `跟随本机 ${ENGINE_LABEL[win.profile.engine]} 默认标识`, mono: Boolean(win.profile.userAgent) },
                { label: "启动网页", value: win.profile.startupUrls.join(" , "), mono: true },
                { label: "语言 / 时区", value: `${win.profile.language === "ip" ? "自动跟随代理地区" : "自定义"} / ${win.profile.timezone === "ip" ? "自动跟随代理地区" : "自定义"}` },
                { label: "真实 IP 保护", value: "已开启（防止网页读取本地网络地址）" },
                { label: "IPv6 限制", value: (win.profile.disableIpv6 ?? true) ? "已关闭（仅使用 IPv4 出口）" : "允许使用" },
                { label: "地理位置权限", value: GEO_PROMPT_LABEL[win.profile.geoPrompt] },
                { label: "声音输出", value: win.profile.sound ? "开启" : "静音" },
              ]}
            />
          </Card>

          <Card className={styles.detailCard}>
            <CardHeader title="隔离 Profile 与记录" description="本机存储目录、空间占用与最近活动" />
            <DescriptionList
              labelWidth={104}
              gap={16}
              items={[
                { label: "环境编号", value: win.code, mono: true },
                { label: "Profile 目录", value: runtime?.profileDir ?? win.profileKey, mono: true },
                {
                  label: "目录状态",
                  value: runtime?.profileExists ? `已初始化 · ${formatBytes(runtime.profileSizeBytes)}` : "尚未初始化（首次打开后创建）",
                },
                { label: "关联账号", value: linkedAccount ? linkedAccount.name : "独立环境（未绑定账号）" },
                { label: "最近检测", value: formatTimestamp(lastCheck?.checkedAt) },
                { label: "最近启动", value: formatTimestamp(win.lastLaunchedAt) },
              ]}
            />
            <div className={styles.profileFooter}>
              <span className={styles.heroMeta}>Cookie 与站点登录态仅保存在此目录中</span>
              <Button size="sm" variant="secondary" icon={<FolderOpen size={14} strokeWidth={1.9} />} onClick={() => void handleOpenProfileDir()}>
                打开目录
              </Button>
            </div>
          </Card>
        </div>
      </div>
    </Page>
  );
}
