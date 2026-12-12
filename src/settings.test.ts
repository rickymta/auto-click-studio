import { describe, expect, it } from "vitest";

import {
  DEFAULT_SETTINGS,
  hotkeyLabel,
  intervalMs,
  loadSettings,
  normalizeSettings,
  sameHotkey,
  saveSettings,
  toClickConfig,
} from "./settings";

describe("normalizeSettings", () => {
  it("returns defaults for nothing", () => {
    expect(normalizeSettings(null)).toEqual(DEFAULT_SETTINGS);
    expect(normalizeSettings("junk")).toEqual(DEFAULT_SETTINGS);
  });

  it("keeps valid values and fixes bad ones", () => {
    const s = normalizeSettings({
      button: "right",
      clickType: "triple",
      counterLimit: -5,
      interval: { hours: 500, minutes: "7", seconds: 1.9, tenths: null },
      toggleHotkey: { modifier: "Ctrl", key: "F9" },
      recordHotkey: { modifier: "Win", key: "Q" },
      freezePointer: "yes",
    });
    expect(s.mode).toBe("screen");
    expect(normalizeSettings({ mode: "window" }).mode).toBe("window");
    expect(s.button).toBe("right");
    expect(s.clickType).toBe("single");
    expect(s.counterLimit).toBe(1);
    expect(s.interval).toEqual({ hours: 99, minutes: 7, seconds: 1, tenths: 1, hundredths: 0, thousandths: 0 });
    expect(s.toggleHotkey).toEqual({ modifier: "Ctrl", key: "F9" });
    expect(s.recordHotkey).toEqual(DEFAULT_SETTINGS.recordHotkey);
    expect(s.freezePointer).toBe(true);
  });
});

describe("intervalMs", () => {
  it("adds every unit", () => {
    expect(intervalMs({ hours: 1, minutes: 2, seconds: 3, tenths: 4, hundredths: 5, thousandths: 6 })).toBe(
      3_600_000 + 120_000 + 3_000 + 456,
    );
  });

  it("is at least 1 ms", () => {
    expect(intervalMs({ hours: 0, minutes: 0, seconds: 0, tenths: 0, hundredths: 0, thousandths: 0 })).toBe(1);
  });
});

describe("hotkeys", () => {
  it("labels", () => {
    expect(hotkeyLabel({ modifier: "None", key: "F3" })).toBe("F3");
    expect(hotkeyLabel({ modifier: "Ctrl+Alt", key: "F3" })).toBe("Ctrl+Alt+F3");
    expect(hotkeyLabel({ modifier: "Ctrl", key: "None" })).toBeNull();
  });

  it("two turned-off hotkeys do not clash", () => {
    expect(sameHotkey({ modifier: "None", key: "None" }, { modifier: "None", key: "None" })).toBe(false);
    expect(sameHotkey({ modifier: "Alt", key: "F2" }, { modifier: "Alt", key: "F2" })).toBe(true);
    expect(sameHotkey({ modifier: "Alt", key: "F2" }, { modifier: "Ctrl", key: "F2" })).toBe(false);
  });
});

describe("storage", () => {
  it("round-trips and survives broken JSON", () => {
    const store = new Map<string, string>();
    const storage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) };
    const s = { ...DEFAULT_SETTINGS, button: "middle" as const, keepOnTop: true };
    saveSettings(storage, s);
    expect(loadSettings(storage)).toEqual(s);
    store.set("autoclick-studio.settings", "{broken");
    expect(loadSettings(storage)).toEqual(DEFAULT_SETTINGS);
  });
});

it("toClickConfig leaves out window-only settings", () => {
  const cfg = toClickConfig(DEFAULT_SETTINGS);
  expect(cfg).not.toHaveProperty("keepOnTop");
  expect(cfg).not.toHaveProperty("toggleHotkey");
  expect(cfg.interval).toEqual(DEFAULT_SETTINGS.interval);
});
