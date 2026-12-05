import { useMemo } from "react";
import { useNavigate } from "react-router-dom";
import { Page } from "@/components/layout/Page";
import { Button, InlineNote } from "@/components/ui";
import { BasicSettingsPanel } from "@/features/add-account/BasicSettingsPanel";
import { WindowProxyPanel } from "@/features/add-account/WindowProxyPanel";
import addAccountStyles from "@/features/add-account/AddAccount.module.css";
import { useAppData } from "@/lib/store";
import { useWindowForm } from "./useWindowForm";
import { WindowMetaCard } from "./WindowMetaCard";
import { collectWindowGroups, DEFAULT_WINDOW_GROUP, nextEnvCode } from "./windowUtils";
import styles from "./WindowForm.module.css";

/** 15 · 新建环境与分组校验 */
export function CreateWindowPage() {
  const navigate = useNavigate();
  const { snapshot } = useAppData();
  const form = useWindowForm(null);
  const windows = snapshot?.windows ?? [];

  const existingGroups = useMemo(() => collectWindowGroups(windows), [windows]);
  const groupCounts = useMemo(() => {
    const map = new Map<string, number>();
    for (const w of windows) {
      const g = w.group.trim() || DEFAULT_WINDOW_GROUP;
      map.set(g, (map.get(g) ?? 0) + 1);
    }
    return map;
  }, [windows]);

  const previewCode = useMemo(() => nextEnvCode(windows), [windows]);

  const handleSubmit = async (openCheckAfter: boolean) => {
    const created = await form.submitCreate();
    if (!created) return;
    navigate(openCheckAfter ? `/windows/${encodeURIComponent(created.id)}/check` : "/windows");
  };

  return (
    <Page
      crumbs={[
        { label: "个人工作区", to: "/workspace" },
        { label: "浏览器窗口", to: "/windows" },
        { label: "新建环境" },
      ]}
      title="新建环境"
      subtitle="配置独立浏览器 Profile、代理出口与指纹匹配策略，并按分组归档管理。"
      footer={{
        divider: true,
        note: form.submitError ? (
          <InlineNote tone="danger">{form.submitError}</InlineNote>
        ) : (
          "创建后即生成独立环境配置；首次打开浏览器时在应用数据目录初始化 Profile。"
        ),
        actions: (
          <>
            <Button onClick={() => navigate("/windows")} disabled={form.submitting}>
              取消
            </Button>
            <Button variant="secondary" loading={form.submitting} onClick={() => void handleSubmit(false)}>
              仅创建环境
            </Button>
            <Button type="submit" form="create-window-form" variant="primary" loading={form.submitting}>
              创建并检测
            </Button>
          </>
        ),
      }}
    >
      <form
        id="create-window-form"
        className={styles.stage}
        onSubmit={(e) => {
          e.preventDefault();
          void handleSubmit(true);
        }}
        noValidate
      >
        <WindowMetaCard
          title="环境归属与分组"
          description="可选择归入已有分组或输入新分组名，也支持直接关联到未绑定窗口的 Claude 账号。"
          code={previewCode}
          group={form.group}
          onGroupChange={form.setGroup}
          groupError={form.groupError}
          existingGroups={existingGroups}
          groupCounts={groupCounts}
          accountId={form.accountId}
          onAccountIdChange={form.setAccountId}
          accountOptions={form.accountOptions}
          accountError={form.accountError}
        />

        <div className={addAccountStyles.windowGrid}>
          <WindowProxyPanel flow={form} />
          <BasicSettingsPanel flow={form} />
        </div>
      </form>
    </Page>
  );
}
