import { describe, expect, it } from "vitest";
import { api } from "@/lib/api";
import { defaultBrowserProfile, defaultProviderRuntime } from "@/lib/defaults";

describe("account deletion", () => {
  it("protects the built-in default account, unbinds linked windows, and switches active account back to default", async () => {
    await expect(api.deleteAccount("default")).rejects.toContain("默认账号不能删除");

    const created = await api.createAccount({
      name: "待删除测试账号",
      proxy: { mode: "system", custom: null, poolProxyId: null },
      browser: defaultBrowserProfile("待删除测试窗口"),
      runtime: defaultProviderRuntime(),
    });

    const switched = await api.switchAccount(created.id);
    expect(switched.currentAccountId).toBe(created.id);
    const linked = switched.windows.find((w) => w.accountId === created.id);
    expect(linked).toBeTruthy();

    const afterDelete = await api.deleteAccount(created.id, true);
    expect(afterDelete.accounts.some((a) => a.id === created.id)).toBe(false);
    expect(afterDelete.currentAccountId).toBe("default");
    const preservedWindow = afterDelete.windows.find((w) => w.id === linked!.id);
    expect(preservedWindow).toBeTruthy();
    expect(preservedWindow?.accountId).toBeNull();
  });
});
