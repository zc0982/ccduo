import { useNavigate } from "react-router-dom";
import { Page } from "@/components/layout/Page";
import { Button, Segmented, Stepper } from "@/components/ui";
import { BasicSettingsPanel } from "./BasicSettingsPanel";
import { ConfirmStep } from "./ConfirmStep";
import { ExistingWindowPanel } from "./ExistingWindowPanel";
import { LaunchFailed, WaitingLogin } from "./LaunchStatus";
import { useAddAccountFlow, type WindowBindingMode } from "./useAddAccountFlow";
import { WindowProxyPanel } from "./WindowProxyPanel";
import styles from "./AddAccount.module.css";

/** 06 · 分步添加账号：关联窗口 → 确认（含运行时配置） → 等待登录 / 打开失败 */
export function AddAccountPage() {
  const navigate = useNavigate();
  const flow = useAddAccountFlow();
  const { phase, isEditing } = flow;

  const steps = ["关联浏览器窗口", isEditing ? "配置运行时" : "添加账号"] as const;
  const pageTitle = isEditing ? "关联窗口与运行时" : "添加账号";
  const pageSubtitle = isEditing
    ? `为「${flow.accountName || "当前账号"}」绑定独立浏览器窗口与代理，并调整 Claude 运行时。`
    : "先选择已有浏览器窗口或新建窗口，再配置运行时并登录本人的 Claude 账号。";

  const bindingOptions: { value: WindowBindingMode; label: string }[] = [
    {
      value: "existing",
      label:
        flow.selectableWindows.length > 0
          ? `选择已有窗口（${flow.selectableWindows.length} 可用）`
          : "选择已有窗口",
    },
    { value: "new", label: "新建浏览器窗口" },
  ];

  const footer =
    phase === "window"
      ? {
          divider: true,
          note:
            flow.windowBindingMode === "existing"
              ? "将直接复用所选窗口的代理、Profile 与登录态。"
              : "窗口设置将随账号保留。",
          actions: (
            <>
              <Button type="button" className={styles.w112} onClick={() => navigate("/accounts")}>
                取消
              </Button>
              <Button type="submit" form="add-account-window-form" variant="primary" className={styles.w152}>
                下一步
              </Button>
            </>
          ),
        }
      : phase === "confirm"
        ? {
            divider: true,
            note: "保存后将自动打开关联浏览器，前往 Claude 登录。",
            actions: (
              <>
                <Button type="button" className={styles.w112} disabled={flow.submitting} onClick={() => flow.editWindow()}>
                  上一步
                </Button>
                <Button type="submit" form="add-account-confirm-form" variant="primary" className={styles.w160} loading={flow.submitting}>
                  {isEditing ? "保存并打开浏览器" : "添加账号"}
                </Button>
              </>
            ),
          }
        : phase === "waiting"
          ? { note: "当前展示等待登录状态，不代表已登录成功。" }
          : undefined;

  return (
    <Page
      crumbs={[{ label: "个人工作区", to: "/workspace" }, { label: "账号管理", to: "/accounts" }, { label: pageTitle }]}
      title={pageTitle}
      subtitle={pageSubtitle}
      footer={footer}
    >
      <Stepper steps={steps} current={phase === "window" ? 0 : 1} className={styles.stepper} />

      <div key={phase} className={styles.stage}>
        {phase === "window" && (
          <form
            id="add-account-window-form"
            className={styles.windowForm}
            onSubmit={(e) => {
              e.preventDefault();
              flow.goConfirm();
            }}
            noValidate
          >
            <div className={styles.bindingBar}>
              <span className={styles.bindingLabel}>窗口来源</span>
              <Segmented
                size="sm"
                options={bindingOptions}
                value={flow.windowBindingMode}
                onChange={flow.setWindowBindingMode}
                aria-label="选择浏览器窗口来源"
              />
              <span className={styles.bindingHint}>
                {flow.windowBindingMode === "existing"
                  ? "直接绑定你在「浏览器窗口」中已建好的环境"
                  : "创建一套新的独立浏览器 Profile 与代理配置"}
              </span>
            </div>

            <div className={styles.windowGrid}>
              {flow.windowBindingMode === "existing" ? (
                <ExistingWindowPanel flow={flow} />
              ) : (
                <>
                  <WindowProxyPanel flow={flow} />
                  <BasicSettingsPanel flow={flow} />
                </>
              )}
            </div>
          </form>
        )}
        {phase === "confirm" && <ConfirmStep flow={flow} />}
        {phase === "waiting" && <WaitingLogin flow={flow} />}
        {phase === "failed" && <LaunchFailed flow={flow} />}
      </div>
    </Page>
  );
}
