import { createElement } from "react";
import { describe, expect, it } from "vitest";
import { formatDocumentTitle } from "@/components/layout/Page";
import { resolveRovingTabIndex } from "@/components/ui/Segmented";
import { isImeComposing } from "@/lib/keyboard";

describe("accessibility & keyboard helpers", () => {
  it("detects IME composition across native isComposing and Safari keyCode 229", () => {
    expect(isImeComposing({ nativeEvent: { isComposing: true }, keyCode: 13 })).toBe(true);
    expect(isImeComposing({ isComposing: true })).toBe(true);
    expect(isImeComposing({ nativeEvent: { isComposing: false }, keyCode: 229 })).toBe(true);
    expect(isImeComposing({ nativeEvent: { isComposing: false }, keyCode: 13 })).toBe(false);
    expect(isImeComposing({})).toBe(false);
  });

  it("keeps Segmented roving tabIndex reachable even when value has no enabled match", () => {
    const options = [
      { value: "a", disabled: false },
      { value: "b", disabled: false },
      { value: "c", disabled: true },
    ];
    expect(options.map((_, i) => resolveRovingTabIndex(options, "b", i))).toEqual([-1, 0, -1]);
    // Unknown value falls back to first enabled item
    expect(options.map((_, i) => resolveRovingTabIndex(options, "missing", i))).toEqual([0, -1, -1]);
    // Disabled active value falls back to first enabled item
    expect(options.map((_, i) => resolveRovingTabIndex(options, "c", i))).toEqual([0, -1, -1]);
    // First item disabled -> falls back to second item
    const firstDisabled = [
      { value: "a", disabled: true },
      { value: "b", disabled: false },
    ];
    expect(firstDisabled.map((_, i) => resolveRovingTabIndex(firstDisabled, "missing", i))).toEqual([-1, 0]);
  });

  it("formats document titles from string title or trailing breadcrumb", () => {
    expect(formatDocumentTitle("浏览器窗口", [{ label: "个人工作区" }])).toBe("浏览器窗口 · CCDuo");
    expect(
      formatDocumentTitle(createElement("span", null, "自定义标题"), [{ label: "个人工作区" }, { label: "使用说明" }]),
    ).toBe("使用说明 · CCDuo");
    expect(formatDocumentTitle("", [])).toBe("CCDuo");
  });
});
