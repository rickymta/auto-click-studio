import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import {
  COUNTER_MAX,
  DEFAULT_SETTINGS,
  INTERVAL_MAX,
  KEYS,
  MODIFIERS,
  clampInt,
  hotkeyLabel,
  intervalMs,
  loadSettings,
  sameHotkey,
  saveSettings,
  toClickConfig,
  type Hotkey,
  type Interval,
  type Settings,
} from "./settings";

interface Status {
  running: boolean;
  clicks: number;
}

interface WindowInfo {
  hwnd: number;
  title: string;
  process: string;
}

// Outside Tauri (plain browser preview) the backend calls do nothing.
const tauri = isTauri();
function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T | undefined> {
  return tauri ? invoke<T>(cmd, args) : Promise.resolve(undefined);
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const el = {
  app: document.querySelector<HTMLElement>(".app")!,
  modes: [...document.querySelectorAll<HTMLInputElement>('input[name="mode"]')],
  targetWindow: $<HTMLSelectElement>("targetWindow"),
  refreshWindows: $<HTMLButtonElement>("refreshWindows"),
  targetHint: $<HTMLParagraphElement>("targetHint"),
  button: $<HTMLSelectElement>("button"),
  clickType: $<HTMLSelectElement>("clickType"),
  counterEnabled: $<HTMLInputElement>("counterEnabled"),
  counterLimit: $<HTMLInputElement>("counterLimit"),
  intervals: [...document.querySelectorAll<HTMLInputElement>("[data-interval]")],
  toggleModifier: $<HTMLSelectElement>("toggleModifier"),
  toggleKey: $<HTMLSelectElement>("toggleKey"),
  recordModifier: $<HTMLSelectElement>("recordModifier"),
  recordKey: $<HTMLSelectElement>("recordKey"),
  freezePointer: $<HTMLInputElement>("freezePointer"),
  keepOnTop: $<HTMLInputElement>("keepOnTop"),
  hideOnStart: $<HTMLInputElement>("hideOnStart"),
  showOnStop: $<HTMLInputElement>("showOnStop"),
  smartClick: $<HTMLInputElement>("smartClick"),
  recordCount: $<HTMLOutputElement>("recordCount"),
  clearRecords: $<HTMLButtonElement>("clearRecords"),
  resetSettings: $<HTMLButtonElement>("resetSettings"),
  helpButton: $<HTMLButtonElement>("helpButton"),
  helpDialog: $<HTMLDialogElement>("helpDialog"),
  status: $<HTMLDivElement>("status"),
  statusTitle: $<HTMLElement>("statusTitle"),
  statusDetail: $<HTMLElement>("statusDetail"),
  message: $<HTMLParagraphElement>("message"),
};

/** Controls that change how clicking runs; locked while it runs. */
const runControls: (HTMLInputElement | HTMLSelectElement | HTMLButtonElement)[] = [
  ...el.modes,
  el.targetWindow,
  el.refreshWindows,
  el.button,
  el.clickType,
  el.counterEnabled,
  el.counterLimit,
  ...el.intervals,
  el.freezePointer,
  el.hideOnStart,
  el.showOnStop,
  el.smartClick,
  el.toggleModifier,
  el.toggleKey,
  el.recordModifier,
  el.recordKey,
  el.clearRecords,
  el.resetSettings,
];

let settings: Settings = loadSettings(localStorage);
let status: Status = { running: false, clicks: 0 };
let windows: WindowInfo[] = [];
let target: WindowInfo | null = null;
let recordCount = 0;
let messageTimer: number | undefined;

function fillOptions(select: HTMLSelectElement, values: readonly string[]) {
  select.replaceChildren(...values.map((v) => new Option(v, v)));
}

function showMessage(text: string) {
  el.message.textContent = text;
  el.message.hidden = false;
  window.clearTimeout(messageTimer);
  messageTimer = window.setTimeout(() => (el.message.hidden = true), 5000);
}

function formatInterval(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  if (ms < 60_000) return `${+(ms / 1000).toFixed(3)} s`;
  const h = Math.floor(ms / 3_600_000);
  const m = Math.floor((ms % 3_600_000) / 60_000);
  const s = +((ms % 60_000) / 1000).toFixed(3);
  return [h && `${h} h`, m && `${m} min`, s && `${s} s`].filter(Boolean).join(" ");
}

function windowLabel(w: WindowInfo): string {
  const title = w.title.length > 60 ? `${w.title.slice(0, 57)}…` : w.title;
  return w.process ? `${title} — ${w.process}` : title;
}

function renderTarget() {
  const list = target && !windows.some((w) => w.hwnd === target!.hwnd) ? [target, ...windows] : windows;
  const none = new Option(list.length ? "— Choose a window —" : "— No windows found —", "");
  el.targetWindow.replaceChildren(none, ...list.map((w) => new Option(windowLabel(w), String(w.hwnd))));
  el.targetWindow.value = target ? String(target.hwnd) : "";
  el.targetWindow.title = target ? windowLabel(target) : "";
  renderHint();
}

function renderHint() {
  const key = hotkeyLabel(settings.recordHotkey);
  const pick = key ? `point inside it and press ${key}` : "set a Record hotkey to pick a spot";
  let hint: string;
  if (!target) {
    hint = `Choose a window above, or ${pick}.`;
  } else if (recordCount === 0) {
    hint = `Clicks the middle of the window. To click a spot, ${pick}.`;
  } else if (settings.smartClick && recordCount > 1) {
    hint = `Clicks ${recordCount} picked spots in turn. The pointer stays free.`;
  } else {
    hint = `Clicks the last picked spot. The pointer stays free.`;
  }
  el.targetHint.textContent = hint;
  el.targetHint.classList.toggle("warn", !target);
}

async function refreshWindows() {
  windows = (await call<WindowInfo[]>("list_windows")) ?? [];
  renderTarget();
}

function render() {
  for (const radio of el.modes) radio.checked = radio.value === settings.mode;
  el.app.classList.toggle("screen-mode", settings.mode === "screen");
  el.button.value = settings.button;
  el.clickType.value = settings.clickType;
  el.counterEnabled.checked = settings.counterEnabled;
  el.counterLimit.value = String(settings.counterLimit);
  for (const input of el.intervals) {
    input.value = String(settings.interval[input.dataset.interval as keyof Interval]);
  }
  el.toggleModifier.value = settings.toggleHotkey.modifier;
  el.toggleKey.value = settings.toggleHotkey.key;
  el.recordModifier.value = settings.recordHotkey.modifier;
  el.recordKey.value = settings.recordHotkey.key;
  el.freezePointer.checked = settings.freezePointer;
  el.keepOnTop.checked = settings.keepOnTop;
  el.hideOnStart.checked = settings.hideOnStart;
  el.showOnStop.checked = settings.showOnStop;
  el.smartClick.checked = settings.smartClick;
  renderStatus();
  renderHint();
}

function renderStatus() {
  const key = hotkeyLabel(settings.toggleHotkey);
  el.status.classList.toggle("running", status.running);
  for (const control of runControls) control.disabled = status.running;
  el.counterLimit.disabled ||= !settings.counterEnabled;
  // Background clicks never move the pointer, so there is nothing to freeze.
  el.freezePointer.disabled ||= settings.mode === "window";
  el.app.classList.toggle("screen-mode", settings.mode === "screen");

  if (status.running) {
    el.statusTitle.textContent = "AUTOCLICK IS RUNNING";
    const count = settings.counterEnabled
      ? `${status.clicks} / ${settings.counterLimit} clicks`
      : `${status.clicks} clicks`;
    el.statusDetail.textContent = key ? `${count} · press ${key} to stop` : count;
  } else {
    el.statusTitle.textContent = "AUTOCLICK IS STOPPED";
    const where = settings.mode === "window" && target ? ` · into ${target.process || "window"}` : "";
    const every = `every ${formatInterval(intervalMs(settings.interval))}${where}`;
    el.statusDetail.textContent = key
      ? `Press ${key} to start · ${every}`
      : `Choose an Auto Click hotkey to start · ${every}`;
  }
}

async function commit(next: Settings) {
  settings = next;
  saveSettings(localStorage, settings);
  renderStatus();
  renderHint();
  await call("set_config", { config: toClickConfig(settings) });
}

async function applyHotkeys(toggle: Hotkey, record: Hotkey) {
  if (sameHotkey(toggle, record)) {
    showMessage("Auto Click and Record hotkeys must be different.");
    render();
    return;
  }
  try {
    await call("set_hotkeys", { toggle, record });
    await commit({ ...settings, toggleHotkey: toggle, recordHotkey: record });
  } catch (e) {
    showMessage(String(e));
    render();
  }
}

function setRecordCount(count: number) {
  recordCount = count;
  el.recordCount.value = String(count);
  renderHint();
}

function wire() {
  for (const radio of el.modes) {
    radio.addEventListener("change", async () => {
      if (!radio.checked) return;
      await commit({ ...settings, mode: radio.value as Settings["mode"] });
      render();
      if (settings.mode === "window") await refreshWindows();
    });
  }
  el.targetWindow.addEventListener("change", async () => {
    const hwnd = el.targetWindow.value ? Number(el.targetWindow.value) : null;
    try {
      target = (await call<WindowInfo | null>("set_target", { hwnd })) ?? null;
      if (!tauri) target = windows.find((w) => w.hwnd === hwnd) ?? null;
    } catch (e) {
      showMessage(String(e));
      await refreshWindows();
    }
    renderTarget();
    renderStatus();
  });
  el.refreshWindows.addEventListener("click", refreshWindows);

  el.button.addEventListener("change", () =>
    commit({ ...settings, button: el.button.value as Settings["button"] }),
  );
  el.clickType.addEventListener("change", () =>
    commit({ ...settings, clickType: el.clickType.value as Settings["clickType"] }),
  );
  el.counterEnabled.addEventListener("change", () =>
    commit({ ...settings, counterEnabled: el.counterEnabled.checked }),
  );
  el.counterLimit.addEventListener("change", () => {
    const counterLimit = clampInt(el.counterLimit.value, 1, COUNTER_MAX, settings.counterLimit);
    el.counterLimit.value = String(counterLimit);
    commit({ ...settings, counterLimit });
  });
  for (const input of el.intervals) {
    const field = input.dataset.interval as keyof Interval;
    input.addEventListener("change", () => {
      const value = clampInt(input.value, 0, INTERVAL_MAX[field], settings.interval[field]);
      input.value = String(value);
      commit({ ...settings, interval: { ...settings.interval, [field]: value } });
    });
  }

  const checks = ["freezePointer", "hideOnStart", "showOnStop", "smartClick"] as const;
  for (const name of checks) {
    el[name].addEventListener("change", () => commit({ ...settings, [name]: el[name].checked }));
  }
  el.keepOnTop.addEventListener("change", async () => {
    const on = el.keepOnTop.checked;
    try {
      await call("set_always_on_top", { on });
      await commit({ ...settings, keepOnTop: on });
    } catch (e) {
      el.keepOnTop.checked = !on;
      showMessage(String(e));
    }
  });

  const hotkeyFromUi = (modifier: HTMLSelectElement, key: HTMLSelectElement) =>
    ({ modifier: modifier.value, key: key.value }) as Hotkey;
  for (const select of [el.toggleModifier, el.toggleKey, el.recordModifier, el.recordKey]) {
    select.addEventListener("change", () =>
      applyHotkeys(
        hotkeyFromUi(el.toggleModifier, el.toggleKey),
        hotkeyFromUi(el.recordModifier, el.recordKey),
      ),
    );
  }

  el.clearRecords.addEventListener("click", async () => {
    await call("clear_records");
    if (!tauri) setRecordCount(0);
  });
  el.resetSettings.addEventListener("click", async () => {
    await applyHotkeys(DEFAULT_SETTINGS.toggleHotkey, DEFAULT_SETTINGS.recordHotkey);
    await call("set_always_on_top", { on: DEFAULT_SETTINGS.keepOnTop });
    await commit({ ...DEFAULT_SETTINGS });
    render();
  });
  el.helpButton.addEventListener("click", () => el.helpDialog.showModal());
}

async function init() {
  fillOptions(el.toggleModifier, MODIFIERS);
  fillOptions(el.recordModifier, MODIFIERS);
  fillOptions(el.toggleKey, KEYS);
  fillOptions(el.recordKey, KEYS);
  render();
  renderTarget();
  wire();

  if (!tauri) return;

  await listen<Status>("clicker-status", (event) => {
    status = event.payload;
    renderStatus();
  });
  await listen<number>("clicker-records", (event) => setRecordCount(event.payload));
  await listen<WindowInfo | null>("clicker-target", async (event) => {
    target = event.payload;
    await refreshWindows();
    renderStatus();
  });
  await listen<string>("clicker-error", (event) => showMessage(event.payload));

  await call("set_config", { config: toClickConfig(settings) });
  if (settings.keepOnTop) await call("set_always_on_top", { on: true });
  try {
    await call("set_hotkeys", { toggle: settings.toggleHotkey, record: settings.recordHotkey });
  } catch (e) {
    showMessage(String(e));
  }
  target = (await call<WindowInfo | null>("get_target")) ?? null;
  await refreshWindows();
  setRecordCount((await call<number>("record_count")) ?? 0);
  status = { running: (await call<boolean>("is_running")) ?? false, clicks: 0 };
  renderStatus();
}

init();
