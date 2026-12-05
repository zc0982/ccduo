import { PanelsTopLeft, Terminal, UserRound } from "lucide-react";
import {
  Badge,
  Button,
  Card,
  CardHeader,
  DescriptionList,
  Divider,
  FormRow,
  InlineNote,
  Segmented,
  Select,
  TextInput,
  Toggle,
} from "@/components/ui";
import { CLAUDE_MODELS, EFFORT_OPTIONS, ENGINE_LABEL, OS_LABEL, PROXY_MODE_LABEL, modelLabel } from "@/lib/defaults";
import { proxyLabel } from "@/lib/proxy";
import { toProxyConfig, type AddAccountFlow } from "./useAddAccountFlow";
import styles from "./AddAccount.module.css";

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/** Step 2 · 添加账号：账号名称 + Provider 运行时实例 + 关联窗口摘要。 */
export function ConfirmStep({ flow }: { flow: AddAccountFlow }) {
  const {
    browser,
    proxy,
    proxies,
    windowBindingMode,
    selectedWindow,
    accountName,
    setAccountName,
    accountNameError,
    runtime,
    updateRuntime,
    startupUrlsText,
    submitError,
    isEditing,
  } = flow;
  const usingExisting = windowBindingMode === "existing" && Boolean(selectedWindow);
  const effectiveBrowser = usingExisting && selectedWindow ? selectedWindow.profile : browser;
  const effectiveProxy = usingExisting && selectedWindow ? selectedWindow.proxy : toProxyConfig(proxy);
  const urls =
    usingExisting && selectedWindow
      ? selectedWindow.profile.startupUrls
      : startupUrlsText
          .split(/\r?\n/)
          .map((u) => u.trim())
          .filter(Boolean);
  const proxyDetail =
    effectiveProxy.mode === "system"
      ? PROXY_MODE_LABEL.system
      : `${PROXY_MODE_LABEL[effectiveProxy.mode]} · ${proxyLabel(effectiveProxy, proxies)}`;
  const matchByIp = effectiveBrowser.language === "ip" && effectiveBrowser.timezone === "ip";

  return (
    <div className={styles.confirm}>
      <form
        id="add-account-confirm-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (!flow.submitting) void flow.submit();
        }}
        noValidate
      >
        <Card className={styles.accountCard}>
          <CardHeader
            title="账号信息与运行时"
            description="账号身份、浏览器窗口与 Claude Provider 运行时实例将绑定在一起。"
            aside={runtime.t3InstanceId ? <Badge tone="neutral">T3 · {runtime.t3InstanceId}</Badge> : undefined}
          />
          <FormRow layout="stacked" label="账号名称" error={accountNameError} className={styles.nameRow}>
            {(id, describedBy) => (
              <TextInput
                id={id}
                aria-describedby={describedBy}
                size="lg"
                autoFocus
                maxLength={40}
                value={accountName}
                invalid={!!accountNameError}
                onChange={(e) => setAccountName(e.target.value)}
              />
            )}
          </FormRow>

          <Divider className={styles.runtimeDivider} />

          <div className={styles.runtimeSection}>
            <div className={styles.runtimeHeader}>
              <Terminal size={18} strokeWidth={1.8} className={styles.runtimeIcon} aria-hidden />
              <span>Provider 运行时实例</span>
            </div>

            <FormRow label="默认模型" labelWidth={104}>
              {(id) => (
                <Select
                  id={id}
                  options={CLAUDE_MODELS}
                  value={runtime.defaultModel}
                  onChange={(e) => updateRuntime({ defaultModel: e.target.value })}
                />
              )}
            </FormRow>

            <FormRow label="推理强度" labelWidth={104}>
              <Segmented
                size="sm"
                options={EFFORT_OPTIONS}
                value={runtime.effort ?? ""}
                onChange={(value) => updateRuntime({ effort: value || null })}
                aria-label="推理强度"
              />
            </FormRow>

            <FormRow label="CLI 路径" labelWidth={104} hint="留空时自动探测 claude / claude.cmd">
              {(id, describedBy) => (
                <TextInput
                  id={id}
                  aria-describedby={describedBy}
                  mono
                  placeholder="留空自动探测本机 Claude CLI"
                  value={runtime.binaryPath}
                  onChange={(e) => updateRuntime({ binaryPath: e.target.value })}
                />
              )}
            </FormRow>

          <div className={styles.runtimeToggles}>
            <FormRow label="注入账号代理" labelWidth={104}>
              {(id) => (
                <div className={styles.toggleInline}>
                  <Toggle
                    id={id}
                    checked={runtime.injectProxyEnv}
                    onChange={(checked) => updateRuntime({ injectProxyEnv: checked })}
                    aria-label="CLI 注入账号代理"
                  />
                  <span className={styles.toggleDesc}>启动 CLI 时注入 HTTP_PROXY / HTTPS_PROXY</span>
                </div>
              )}
            </FormRow>

            <FormRow label="绑定专用浏览器" labelWidth={104}>
              {(id) => (
                <div className={styles.toggleInline}>
                  <Toggle
                    id={id}
                    checked={runtime.injectBrowserEnv ?? true}
                    onChange={(checked) => updateRuntime({ injectBrowserEnv: checked })}
                    aria-label="CLI 绑定专用浏览器"
                  />
                  <span className={styles.toggleDesc}>注入 BROWSER 指向此关联浏览器，打开链接不跳系统浏览器</span>
                </div>
              )}
            </FormRow>

            <FormRow label="Fast Mode" labelWidth={104}>
              {(id) => (
                <div className={styles.toggleInline}>
                  <Toggle
                    id={id}
                    checked={runtime.fastMode}
                    onChange={(checked) => updateRuntime({ fastMode: checked })}
                    aria-label="Fast Mode"
                  />
                  <span className={styles.toggleDesc}>记录该实例的快速模式偏好</span>
                </div>
              )}
            </FormRow>
          </div>

          <InlineNote size="micro" className={styles.configNote}>
            {runtime.t3InstanceId ? (
              <>
                来自 T3 Code 实例 <span className="mono">{runtime.t3InstanceId}</span>，配置目录：
                <span className="mono">{runtime.configDir || "~/.claude"}</span>（只读复用）。
              </>
            ) : runtime.configDir ? (
              <>
                独立凭据目录：<span className="mono">{runtime.configDir}</span>（共享 ~/.claude 工作区资产）。
              </>
            ) : (
              "保存后自动创建独立凭据目录（CLAUDE_CONFIG_DIR），并通过软链接 / Windows Junction 共享 ~/.claude 资产。"
            )}
          </InlineNote>
        </div>

        <Divider className={styles.accountDivider} />
        <div className={styles.feature}>
          <UserRound className={styles.featureIcon} size={24} strokeWidth={1.8} aria-hidden />
          <div>
            <p className={styles.featureTitle}>{isEditing ? "保留现有身份与配置" : "从空身份开始"}</p>
            <p className={styles.featureText}>打开浏览器窗口并登录成功后，关联本人的 Claude 身份。</p>
          </div>
        </div>
        <p className={styles.passwordNote}>无需在 CCDuo 中填写 Claude 密码。</p>
          {submitError && (
            <InlineNote tone="danger" className={styles.submitError}>
              保存失败：{submitError}
            </InlineNote>
          )}
        </Card>
      </form>

      <aside className={styles.summary} aria-label="关联的浏览器窗口">
        <div className={styles.summaryTitleRow}>
          <h2 className={styles.summaryTitle}>关联的浏览器窗口</h2>
          {usingExisting && <Badge tone="accent">复用已有窗口</Badge>}
        </div>
        <p className={styles.windowName}>{effectiveBrowser.name}</p>
        <DescriptionList
          gap={24}
          items={[
            { label: "代理 IP", value: proxyDetail },
            { label: "系统 / 内核", value: `${OS_LABEL[effectiveBrowser.os]} / ${ENGINE_LABEL[effectiveBrowser.engine]}` },
            { label: "语言 / 时区", value: matchByIp ? "基于 IP 匹配" : "自定义" },
            { label: "默认模型", value: modelLabel(runtime.defaultModel) },
            { label: "启动网页", value: urls.length > 1 ? `${hostOf(urls[0])} 等 ${urls.length} 个` : hostOf(urls[0] ?? "") },
          ]}
        />
        <Divider className={styles.summaryDivider} />
        <p className={styles.summaryFeature}>
          <PanelsTopLeft size={22} strokeWidth={1.8} aria-hidden />
          在关联浏览器中完成登录
        </p>
        <p className={styles.featureText}>
          {usingExisting
            ? `点击“${isEditing ? "保存并打开浏览器" : "添加账号"}”后，将直接复用并聚焦已有窗口「${effectiveBrowser.name}」。`
            : `点击“${isEditing ? "保存并打开浏览器" : "添加账号"}”后，自动打开该窗口并跳转至 Claude 登录页。`}
        </p>
        <Button type="button" className={styles.editWindow} onClick={() => flow.editWindow()}>
          {usingExisting ? "重选或新建窗口" : "修改窗口设置"}
        </Button>
      </aside>
    </div>
  );
}
