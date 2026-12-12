// Settings as the window shows them, how they are saved, and what Rust receives.

export const MODIFIERS = ["None", "Ctrl", "Alt", "Shift", "Ctrl+Shift", "Ctrl+Alt", "Alt+Shift"] as const;
export const KEYS = ["None", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"] as const;
export const BUTTONS = ["left", "right", "middle"] as const;
export const CLICK_TYPES = ["single", "double"] as const;
export const CLICK_MODES = ["screen", "window"] as const;

export type Modifier = (typeof MODIFIERS)[number];
export type Key = (typeof KEYS)[number];
export type MouseButton = (typeof BUTTONS)[number];
export type ClickType = (typeof CLICK_TYPES)[number];
export type ClickMode = (typeof CLICK_MODES)[number];

export interface Hotkey {
  modifier: Modifier;
  key: Key;
}

export interface Interval {
  hours: number;
  minutes: number;
  seconds: number;
  tenths: number;
  hundredths: number;
  thousandths: number;
}

export interface Settings {
  /** screen: real mouse, the pointer moves; window: background clicks into one window. */
  mode: ClickMode;
  button: MouseButton;
  clickType: ClickType;
  counterEnabled: boolean;
  counterLimit: number;
  interval: Interval;
  freezePointer: boolean;
  keepOnTop: boolean;
  hideOnStart: boolean;
  showOnStop: boolean;
  smartClick: boolean;
  toggleHotkey: Hotkey;
  recordHotkey: Hotkey;
}

/** Upper bound of each interval field. */
export const INTERVAL_MAX: Interval = {
  hours: 99,
  minutes: 59,
  seconds: 59,
  tenths: 9,
  hundredths: 9,
  thousandths: 9,
};

export const COUNTER_MAX = 999_999_999;

export const DEFAULT_SETTINGS: Settings = {
  mode: "screen",
  button: "left",
  clickType: "single",
  counterEnabled: false,
  counterLimit: 100,
  interval: { hours: 0, minutes: 0, seconds: 0, tenths: 1, hundredths: 0, thousandths: 0 },
  freezePointer: true,
  keepOnTop: false,
  hideOnStart: false,
  showOnStop: false,
  smartClick: false,
  toggleHotkey: { modifier: "None", key: "F3" },
  recordHotkey: { modifier: "None", key: "F4" },
};

export function clampInt(value: unknown, min: number, max: number, fallback: number): number {
  const n = typeof value === "number" ? value : Number.parseInt(String(value), 10);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, Math.trunc(n)));
}

function pick<T extends string>(value: unknown, allowed: readonly T[], fallback: T): T {
  return allowed.includes(value as T) ? (value as T) : fallback;
}

function bool(value: unknown, fallback: boolean): boolean {
  return typeof value === "boolean" ? value : fallback;
}

function hotkey(value: unknown, fallback: Hotkey): Hotkey {
  const v = (value ?? {}) as Partial<Hotkey>;
  return { modifier: pick(v.modifier, MODIFIERS, fallback.modifier), key: pick(v.key, KEYS, fallback.key) };
}

/** Turns anything (saved JSON, possibly old or edited by hand) into valid settings. */
export function normalizeSettings(raw: unknown): Settings {
  const d = DEFAULT_SETTINGS;
  const v = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const iv = (v.interval && typeof v.interval === "object" ? v.interval : {}) as Record<string, unknown>;
  const interval = {} as Interval;
  for (const field of Object.keys(INTERVAL_MAX) as (keyof Interval)[]) {
    interval[field] = clampInt(iv[field], 0, INTERVAL_MAX[field], d.interval[field]);
  }
  return {
    mode: pick(v.mode, CLICK_MODES, d.mode),
    button: pick(v.button, BUTTONS, d.button),
    clickType: pick(v.clickType, CLICK_TYPES, d.clickType),
    counterEnabled: bool(v.counterEnabled, d.counterEnabled),
    counterLimit: clampInt(v.counterLimit, 1, COUNTER_MAX, d.counterLimit),
    interval,
    freezePointer: bool(v.freezePointer, d.freezePointer),
    keepOnTop: bool(v.keepOnTop, d.keepOnTop),
    hideOnStart: bool(v.hideOnStart, d.hideOnStart),
    showOnStop: bool(v.showOnStop, d.showOnStop),
    smartClick: bool(v.smartClick, d.smartClick),
    toggleHotkey: hotkey(v.toggleHotkey, d.toggleHotkey),
    recordHotkey: hotkey(v.recordHotkey, d.recordHotkey),
  };
}

/** The part of the settings the click loop uses (Rust `ClickConfig`). */
export function toClickConfig(s: Settings) {
  return {
    mode: s.mode,
    button: s.button,
    clickType: s.clickType,
    counterEnabled: s.counterEnabled,
    counterLimit: s.counterLimit,
    interval: s.interval,
    freezePointer: s.freezePointer,
    hideOnStart: s.hideOnStart,
    showOnStop: s.showOnStop,
    smartClick: s.smartClick,
  };
}

/** Same rule as Rust: never below 1 ms. */
export function intervalMs(i: Interval): number {
  const ms =
    i.hours * 3_600_000 + i.minutes * 60_000 + i.seconds * 1_000 + i.tenths * 100 + i.hundredths * 10 + i.thousandths;
  return Math.max(1, ms);
}

export function hotkeyLabel(h: Hotkey): string | null {
  if (h.key === "None") return null;
  return h.modifier === "None" ? h.key : `${h.modifier}+${h.key}`;
}

export function sameHotkey(a: Hotkey, b: Hotkey): boolean {
  return a.key !== "None" && a.key === b.key && a.modifier === b.modifier;
}

const STORAGE_KEY = "autoclick-studio.settings";

export function loadSettings(storage: Pick<Storage, "getItem">): Settings {
  try {
    const raw = storage.getItem(STORAGE_KEY);
    return normalizeSettings(raw ? JSON.parse(raw) : null);
  } catch {
    return normalizeSettings(null);
  }
}

export function saveSettings(storage: Pick<Storage, "setItem">, s: Settings): void {
  storage.setItem(STORAGE_KEY, JSON.stringify(s));
}
