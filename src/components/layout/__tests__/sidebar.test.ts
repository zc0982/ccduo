import { describe, expect, it } from "vitest";
import {
  COLLAPSE_DRAG_THRESHOLD,
  DEFAULT_SIDEBAR_WIDTH,
  MAX_SIDEBAR_WIDTH,
  MIN_SIDEBAR_WIDTH,
  SIDEBAR_OPEN_KEY,
  SIDEBAR_WIDTH_KEY,
  clampSidebarWidth,
  readPersistedSidebarOpen,
  readPersistedSidebarWidth,
  shouldCollapseOnDrag,
} from "../SidebarContext";

describe("SidebarContext helpers", () => {
  it("clamps sidebar widths within allowed bounds and falls back cleanly", () => {
    expect(clampSidebarWidth(120)).toBe(MIN_SIDEBAR_WIDTH);
    expect(clampSidebarWidth(240.6)).toBe(241);
    expect(clampSidebarWidth(500)).toBe(MAX_SIDEBAR_WIDTH);
    expect(clampSidebarWidth(Number.NaN)).toBe(DEFAULT_SIDEBAR_WIDTH);
    expect(clampSidebarWidth(Number.POSITIVE_INFINITY)).toBe(DEFAULT_SIDEBAR_WIDTH);
  });

  it("triggers drag collapse below threshold", () => {
    expect(shouldCollapseOnDrag(COLLAPSE_DRAG_THRESHOLD - 1)).toBe(true);
    expect(shouldCollapseOnDrag(COLLAPSE_DRAG_THRESHOLD)).toBe(false);
    expect(shouldCollapseOnDrag(220)).toBe(false);
    expect(shouldCollapseOnDrag(Number.NaN)).toBe(false);
  });

  it("reads persisted open and width values with safe fallbacks", () => {
    const fake = (map: Record<string, string>) => ({
      getItem: (key: string) => map[key] ?? null,
    });

    expect(readPersistedSidebarOpen(null)).toBe(true);
    expect(readPersistedSidebarOpen(fake({}))).toBe(true);
    expect(readPersistedSidebarOpen(fake({ [SIDEBAR_OPEN_KEY]: "false" }))).toBe(false);
    expect(readPersistedSidebarOpen(fake({ [SIDEBAR_OPEN_KEY]: "true" }))).toBe(true);

    expect(readPersistedSidebarWidth(null)).toBe(DEFAULT_SIDEBAR_WIDTH);
    expect(readPersistedSidebarWidth(fake({ [SIDEBAR_WIDTH_KEY]: "260" }))).toBe(260);
    expect(readPersistedSidebarWidth(fake({ [SIDEBAR_WIDTH_KEY]: "80" }))).toBe(MIN_SIDEBAR_WIDTH);
    expect(readPersistedSidebarWidth(fake({ [SIDEBAR_WIDTH_KEY]: "bad" }))).toBe(DEFAULT_SIDEBAR_WIDTH);

    const throwing = {
      getItem: () => {
        throw new Error("denied");
      },
    };
    expect(readPersistedSidebarOpen(throwing)).toBe(true);
    expect(readPersistedSidebarWidth(throwing)).toBe(DEFAULT_SIDEBAR_WIDTH);
  });
});
