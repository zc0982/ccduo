import { Check, ExternalLink, PanelsTopLeft, ShieldCheck } from "lucide-react";
import { useNavigate } from "react-router-dom";
import { Badge, Button, Card, CardHeader, DescriptionList, Divider, InlineNote } from "@/components/ui";
import { cx } from "@/lib/cx";
import { ENGINE_LABEL, OS_LABEL, PROXY_MODE_LABEL } from "@/lib/defaults";
import { proxyLabel } from "@/lib/proxy";
import type { AddAccountFlow } from "./useAddAccountFlow";
import styles from "./AddAccount.module.css";

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/** Step 1（选择已有窗口模式）左/右两列：选择已创建的浏览器窗口 + 选中窗口配置预览。 */
export function ExistingWindowPanel({ flow }: { flow: AddAccountFlow }) {
  const navigate = useNavigate();
  const {
    windows,
    accounts,
    proxies,
    windowStatuses,
    selectableWindows,
    editingAccountId,
    selectedWindowId,
    setSelectedWindowId,
    selectedWindow,
    existingWindowError,
    setWindowBindingMode,
  } = flow;

  const accountNameById = new Map(accounts.map((a) => [a.id, a.name]));

  const exitSummary = (() => {
    const check = selectedWindow?.lastCheck;
    if (!check) return "尚未检测（打开窗口时将按需要自动补测）";
    if (!check.ok) return `最近检测异常 · ${check.message}`;
    const region = [check.country, check.city].filter(Boolean).join(" / ");
    return [check.exitIp, region, check.timezone].filter(Boolean).join(" · ");
  })();

  const urls = selectedWindow?.profile.startupUrls ?? [];
  const startupSummary =
    urls.length > 1 ? `${hostOf(urls[0])} 等 ${urls.length} 个` : hostOf(urls[0] ?? "https://claude.ai/");

  return (
    <>
      <Card className={styles.panel}>
        <CardHeader
          title="选择已有浏览器窗口"
          description="直接复用已经建好并配置过代理或登录态的窗口，避免重复创建。"
          aside={<Badge tone={selectableWindows.length > 0 ? "accent" : "neutral"}>{selectableWindows.length} 个可用</Badge>}
        />

        {windows.length === 0 ? (
          <div className={styles.existingEmpty}>
            <InlineNote tone="muted">
              当前还没有已创建的浏览器窗口，请切换为「新建浏览器窗口」创建一个新环境。
            </InlineNote>
            <Button type="button" variant="secondary" size="sm" onClick={() => setWindowBindingMode("new")}>
              切换为新建窗口
            </Button>
          </div>
        ) : (
          <fieldset className={styles.existingFieldset}>
            <legend className="visually-hidden">选择要关联的已有浏览器窗口</legend>
            <div className={styles.existingList}>
              {windows.map((win) => {
                const isMine = Boolean(editingAccountId && win.accountId === editingAccountId);
                const takenByOther = Boolean(win.accountId && !isMine);
                const ownerName = win.accountId ? accountNameById.get(win.accountId) ?? win.accountId : null;
                const checked = !takenByOther && selectedWindowId === win.id;
                const running = windowStatuses[win.id]?.status === "running";
                const radioId = `existing-window-${win.id}`;

                return (
                  <label
                    key={win.id}
                    htmlFor={radioId}
                    className={cx(
                      styles.existingOption,
                      checked && styles.existingOptionSelected,
                      takenByOther && styles.existingOptionDisabled,
                    )}
                  >
                    <input
                      id={radioId}
                      type="radio"
                      name="existing-window"
                      value={win.id}
                      checked={checked}
                      disabled={takenByOther}
                      onChange={() => setSelectedWindowId(win.id)}
                      className={styles.existingRadio}
                    />
                    <div className={styles.existingOptionBody}>
                      <div className={styles.existingOptionHead}>
                        <span className={styles.existingOptionName}>{win.profile.name}</span>
                        <span className={cx("mono", styles.existingCode)}>{win.code}</span>
                        {running && <Badge tone="success">运行中</Badge>}
                        {isMine ? (
                          <Badge tone="accent">当前关联</Badge>
                        ) : takenByOther ? (
                          <Badge tone="neutral">已关联 {ownerName}</Badge>
                        ) : (
                          <Badge tone="neutral">空闲可用</Badge>
                        )}
                      </div>
                      <div className={styles.existingOptionMeta}>
                        <span>{win.group || "默认分组"}</span>
                        <span aria-hidden>·</span>
                        <span>{proxyLabel(win.proxy, proxies)}</span>
                        <span aria-hidden>·</span>
                        <span>{ENGINE_LABEL[win.profile.engine]}</span>
                        {win.lastCheck?.ok && win.lastCheck.exitIp && (
                          <>
                            <span aria-hidden>·</span>
                            <span className="mono">
                              {win.lastCheck.exitIp}
                              {win.lastCheck.country ? ` (${win.lastCheck.country})` : ""}
                            </span>
                          </>
                        )}
                      </div>
                    </div>
                    {checked && <Check size={16} strokeWidth={2.2} className={styles.existingCheck} aria-hidden />}
                  </label>
                );
              })}
            </div>
          </fieldset>
        )}

        {windows.length > 0 && selectableWindows.length === 0 && (
          <div className={styles.existingNotice}>
            <InlineNote tone="muted">
              当前所有已有窗口都已关联其他账号；你可以先去「浏览器窗口」解除关联，或直接新建一个窗口。
            </InlineNote>
            <Button type="button" variant="secondary" size="sm" onClick={() => setWindowBindingMode("new")}>
              切换为新建窗口
            </Button>
          </div>
        )}

        {existingWindowError && (
          <div role="alert" className={styles.existingError}>
            <InlineNote tone="danger">{existingWindowError}</InlineNote>
          </div>
        )}
      </Card>

      <Card className={styles.panel}>
        <CardHeader
          title="所选窗口配置预览"
          description="关联后账号代理与 CLI 绑定浏览器将自动同步此窗口的配置。"
          aside={
            selectedWindow ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                icon={<ExternalLink size={14} strokeWidth={1.8} />}
                onClick={() => navigate(`/windows/${encodeURIComponent(selectedWindow.id)}/settings`)}
              >
                编辑窗口
              </Button>
            ) : undefined
          }
        />

        {selectedWindow ? (
          <>
            <div className={styles.previewHead}>
              <PanelsTopLeft size={20} strokeWidth={1.8} className={styles.featureIcon} aria-hidden />
              <div>
                <p className={styles.previewName}>{selectedWindow.profile.name}</p>
                <p className={styles.micro}>
                  {selectedWindow.code} · {selectedWindow.group || "默认分组"}
                </p>
              </div>
            </div>

            <Divider className={styles.modeDivider} />

            <DescriptionList
              gap={18}
              items={[
                {
                  label: "代理出口",
                  value: `${PROXY_MODE_LABEL[selectedWindow.proxy.mode]} · ${proxyLabel(selectedWindow.proxy, proxies)}`,
                },
                {
                  label: "系统 / 内核",
                  value: `${OS_LABEL[selectedWindow.profile.os]} / ${ENGINE_LABEL[selectedWindow.profile.engine]}`,
                },
                {
                  label: "语言 / 时区",
                  value:
                    selectedWindow.profile.language === "ip" && selectedWindow.profile.timezone === "ip"
                      ? "基于 IP 匹配"
                      : "自定义",
                },
                {
                  label: "浏览器特征",
                  value: selectedWindow.profile.userAgent.trim()
                    ? "已自定义浏览器标识"
                    : "使用本机浏览器默认特征",
                },
                {
                  label: "IPv6 限制",
                  value: (selectedWindow.profile.disableIpv6 ?? true) ? "已关闭（仅 IPv4）" : "允许使用",
                },
                {
                  label: "最近实测出口",
                  value: exitSummary,
                },
                {
                  label: "启动网页",
                  value: startupSummary,
                },
              ]}
            />

            <InlineNote icon={<ShieldCheck size={14} strokeWidth={2} />} size="micro" className={styles.fingerprint}>
              复用已有窗口会完整保留其独立 Profile 目录、Cookie 与登录状态，不会覆盖原窗口设置或创建重复目录。
            </InlineNote>
          </>
        ) : (
          <div className={styles.existingEmpty}>
            <InlineNote tone="muted">
              在左侧选择一个可用窗口即可预览其代理出口与环境参数，或切换为「新建浏览器窗口」。
            </InlineNote>
          </div>
        )}
      </Card>
    </>
  );
}
