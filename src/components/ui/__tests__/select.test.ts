import { describe, expect, it } from "vitest";
import { EMPTY_SELECT_SENTINEL, decodeSelectValue, encodeSelectValue } from "../Select";

describe("Select empty-option vs placeholder encoding", () => {
  it("encodes empty string to sentinel when options include an explicit empty option", () => {
    expect(encodeSelectValue("", true)).toBe(EMPTY_SELECT_SENTINEL);
    expect(encodeSelectValue("claude-opus-5-5", true)).toBe("claude-opus-5-5");
    expect(decodeSelectValue(EMPTY_SELECT_SENTINEL)).toBe("");
    expect(decodeSelectValue("claude-opus-5-5")).toBe("claude-opus-5-5");
  });

  it("maps empty string to null when no empty option exists so placeholder renders", () => {
    expect(encodeSelectValue("", false)).toBeNull();
    expect(encodeSelectValue(null, false)).toBeNull();
    expect(encodeSelectValue(undefined, false)).toBeNull();
    expect(encodeSelectValue("px-travel", false)).toBe("px-travel");
    expect(decodeSelectValue(null)).toBe("");
  });
});
