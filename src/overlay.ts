// Full-screen scenario editor: click to add a point, drag to move it, pick one to set its wait.

import { invoke, isTauri } from "@tauri-apps/api/core";

import {
  clampDelay,
  clampToRect,
  cssToStep,
  DEFAULT_DELAY_MS,
  formatDelay,
  moveStep,
  rectToCss,
  roundTime,
  stepToCss,
  type ClientRect,
  type CssPoint,
  type Frame,
  type Scenario,
  type Step,
} from "./scenario";
import { loadSettings, type ClickMode } from "./settings";

interface OverlayData {
  frame: Frame;
  mode: ClickMode;
  window: ClientRect | null;
  windowTitle: string | null;
  scenario: Scenario;
}

const tauri = isTauri();
const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const el = {
  shade: $<HTMLDivElement>("shade"),
  windowBox: $<HTMLDivElement>("windowBox"),
  windowLabel: $<HTMLSpanElement>("windowLabel"),
  lines: document.getElementById("lines") as unknown as SVGSVGElement,
  markers: $<HTMLDivElement>("markers"),
  toolbar: $<HTMLElement>("toolbar"),
  name: $<HTMLInputElement>("name"),
  loops: $<HTMLInputElement>("loops"),
  summary: $<HTMLSpanElement>("summary"),
  moveBar: $<HTMLButtonElement>("moveBar"),
  cancel: $<HTMLButtonElement>("cancel"),
  apply: $<HTMLButtonElement>("apply"),
  save: $<HTMLButtonElement>("save"),
  stepRow: $<HTMLDivElement>("stepRow"),
  stepTitle: $<HTMLElement>("stepTitle"),
  delay: $<HTMLInputElement>("delay"),
  stepButton: $<HTMLSelectElement>("stepButton"),
  stepClick: $<HTMLSelectElement>("stepClick"),
  earlier: $<HTMLButtonElement>("earlier"),
  later: $<HTMLButtonElement>("later"),
  applyDelayAll: $<HTMLButtonElement>("applyDelayAll"),
  deleteStep: $<HTMLButtonElement>("deleteStep"),
  hint: $<HTMLParagraphElement>("hint"),
  toast: $<HTMLDivElement>("toast"),
};

let data: OverlayData;
let steps: Step[] = [];
let selected: number | null = null;
let toastTimer: number | undefined;

/** Sample data so the page can be checked in a plain browser. */
function previewData(): OverlayData {
  const w = window.innerWidth;
  const h = window.innerHeight;
  const step = (x: number, y: number, delayMs: number): Step => ({ x, y, button: "left", clickType: "single", delayMs });
  return {
    frame: { x: 0, y: 0, width: w, height: h, scale: 1 },
    mode: "screen",
    window: null,
    windowTitle: null,
    scenario: {
      id: "",
      name: "Preview",
      mode: "screen",
      target: null,
      loops: 0,
      steps: [step(w * 0.3, h * 0.45, 500), step(w * 0.55, h * 0.6, 1500), step(w * 0.7, h * 0.35, 250)],
    },
  };
}

function showToast(text: string) {
  el.toast.textContent = text;
  el.toast.hidden = false;
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (el.toast.hidden = true), 2500);
}

function windowCss() {
  return data.window ? rectToCss(data.window, data.frame) : null;
}

function toCss(s: Step): CssPoint {
  return stepToCss(s, data.frame, data.window);
}

function render() {
  const points = steps.map(toCss);

  // Lines in click order, plus a faint line back to the start when the scenario repeats.
  const svgNs = "http://www.w3.org/2000/svg";
  el.lines.replaceChildren();
  if (points.length > 1) {
    const path = document.createElementNS(svgNs, "polyline");
    path.setAttribute("class", "path");
    path.setAttribute("points", points.map((p) => `${p.left},${p.top}`).join(" "));
    el.lines.append(path);
    if (Number(el.loops.value) !== 1) {
      const back = document.createElementNS(svgNs, "line");
      const [first, last] = [points[0], points[points.length - 1]];
      back.setAttribute("class", "back");
      back.setAttribute("x1", String(last.left));
      back.setAttribute("y1", String(last.top));
      back.setAttribute("x2", String(first.left));
      back.setAttribute("y2", String(first.top));
      el.lines.append(back);
    }
  }

  el.markers.replaceChildren(
    ...steps.map((s, i) => {
      const m = document.createElement("div");
      m.className = `marker${i === selected ? " selected" : ""}`;
      m.style.left = `${points[i].left}px`;
      m.style.top = `${points[i].top}px`;
      m.dataset.index = String(i);
      const kind = (s.button !== "left" ? s.button[0].toUpperCase() : "") + (s.clickType === "double" ? "×2" : "");
      m.innerHTML = `<span class="num">${i + 1}</span><span class="delay"></span>`;
      if (kind) {
        const k = document.createElement("span");
        k.className = "kind";
        k.textContent = kind;
        m.append(k);
      }
      (m.querySelector(".delay") as HTMLElement).textContent = formatDelay(s.delayMs);
      m.title = `Point ${i + 1}: wait ${formatDelay(s.delayMs)} after clicking`;
      m.addEventListener("pointerdown", (e) => startDrag(e, i));
      return m;
    }),
  );

  const round = roundTime(steps);
  el.summary.textContent = steps.length
    ? `${steps.length} point${steps.length > 1 ? "s" : ""} · one round ${formatDelay(round)}`
    : "No points yet";
  renderStepRow();
}

function renderStepRow() {
  const s = selected === null ? null : steps[selected];
  el.stepRow.hidden = !s;
  if (!s || selected === null) return;
  el.stepTitle.textContent = `Point ${selected + 1}`;
  if (document.activeElement !== el.delay) el.delay.value = String(s.delayMs);
  el.stepButton.value = s.button;
  el.stepClick.value = s.clickType;
  el.earlier.disabled = selected === 0;
  el.later.disabled = selected === steps.length - 1;
}

function select(index: number | null) {
  selected = index;
  render();
}

function addStep(p: CssPoint) {
  const at = cssToStep(p, data.frame, data.window);
  if (!at) {
    showToast("Points must be inside the target window.");
    return;
  }
  const settings = loadSettings(localStorage);
  steps.push({
    ...at,
    button: settings.button,
    clickType: settings.clickType,
    delayMs: steps.at(-1)?.delayMs ?? DEFAULT_DELAY_MS,
  });
  select(steps.length - 1);
}

function startDrag(e: PointerEvent, index: number) {
  e.preventDefault();
  e.stopPropagation();
  const marker = e.currentTarget as HTMLElement;
  marker.setPointerCapture(e.pointerId);
  const start = { x: e.clientX, y: e.clientY };
  const box = windowCss() ?? { left: 0, top: 0, width: window.innerWidth, height: window.innerHeight };
  let moved = false;

  const onMove = (ev: PointerEvent) => {
    if (!moved && Math.hypot(ev.clientX - start.x, ev.clientY - start.y) < 4) return;
    moved = true;
    marker.classList.add("dragging");
    const p = clampToRect({ left: ev.clientX, top: ev.clientY }, box);
    marker.style.left = `${p.left}px`;
    marker.style.top = `${p.top}px`;
  };
  const onUp = (ev: PointerEvent) => {
    marker.removeEventListener("pointermove", onMove);
    marker.removeEventListener("pointerup", onUp);
    marker.removeEventListener("pointercancel", onUp);
    if (moved) {
      const p = clampToRect({ left: ev.clientX, top: ev.clientY }, box);
      const at = cssToStep(p, data.frame, data.window);
      if (at) steps[index] = { ...steps[index], ...at };
    }
    select(index);
  };
  marker.addEventListener("pointermove", onMove);
  marker.addEventListener("pointerup", onUp);
  marker.addEventListener("pointercancel", onUp);
}

function deleteSelected() {
  if (selected === null) return;
  steps.splice(selected, 1);
  select(steps.length ? Math.min(selected, steps.length - 1) : null);
}

function edited(): Scenario {
  return {
    ...data.scenario,
    name: el.name.value.trim(),
    loops: Math.max(0, Math.min(1_000_000, Math.trunc(Number(el.loops.value)) || 0)),
    steps,
  };
}

async function finish(how: "cancel" | "apply" | "save") {
  if (!tauri) {
    showToast(`(preview) ${how}`);
    return;
  }
  try {
    await invoke("overlay_finish", { edited: how === "cancel" ? null : edited(), save: how === "save" });
  } catch (e) {
    showToast(String(e));
  }
}

function wire() {
  el.shade.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    addStep({ left: e.clientX, top: e.clientY });
  });

  el.delay.addEventListener("input", () => {
    if (selected === null) return;
    steps[selected].delayMs = clampDelay(el.delay.value, steps[selected].delayMs);
    render();
  });
  el.delay.addEventListener("change", () => renderStepRow());
  el.stepButton.addEventListener("change", () => {
    if (selected === null) return;
    steps[selected].button = el.stepButton.value as Step["button"];
    render();
  });
  el.stepClick.addEventListener("change", () => {
    if (selected === null) return;
    steps[selected].clickType = el.stepClick.value as Step["clickType"];
    render();
  });
  el.earlier.addEventListener("click", () => reorder(-1));
  el.later.addEventListener("click", () => reorder(1));
  el.applyDelayAll.addEventListener("click", () => {
    if (selected === null) return;
    const delay = steps[selected].delayMs;
    for (const s of steps) s.delayMs = delay;
    render();
  });
  el.deleteStep.addEventListener("click", deleteSelected);
  el.loops.addEventListener("input", render);

  el.moveBar.addEventListener("click", () => el.toolbar.classList.toggle("bottom"));
  el.cancel.addEventListener("click", () => finish("cancel"));
  el.apply.addEventListener("click", () => finish("apply"));
  el.save.addEventListener("click", () => finish("save"));

  document.addEventListener("keydown", (e) => {
    const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement;
    if (e.key === "Escape") {
      if (selected !== null) select(null);
      else finish("cancel");
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      finish("save");
    } else if (!typing && (e.key === "Delete" || e.key === "Backspace")) {
      deleteSelected();
    }
  });
}

function reorder(delta: number) {
  if (selected === null) return;
  const moved = moveStep(steps, selected, delta);
  steps = moved.steps;
  select(moved.index);
}

async function init() {
  data = tauri ? await invoke<OverlayData>("overlay_data") : previewData();
  steps = data.scenario.steps.map((s) => ({ ...s }));
  el.name.value = data.scenario.name;
  el.loops.value = String(data.scenario.loops);

  const box = windowCss();
  if (box) {
    Object.assign(el.windowBox.style, {
      left: `${box.left}px`,
      top: `${box.top}px`,
      width: `${box.width}px`,
      height: `${box.height}px`,
    });
    el.windowLabel.textContent = data.windowTitle ?? "Target window";
    el.windowBox.hidden = false;
    // Keep the bar off the target window when it sits near the top.
    if (box.top < 140) el.toolbar.classList.add("bottom");
  }
  el.hint.textContent =
    (data.mode === "window"
      ? "Click inside the dashed window to add a point (clicks go there in the background). "
      : "Click anywhere to add a point. ") +
    "Drag a point to move it · pick a point to set its wait · Delete removes it · Esc cancels · Ctrl+S saves.";

  wire();
  render();
}

init().catch((e) => showToast(String(e)));
