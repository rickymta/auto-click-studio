// Scenario types shared with Rust, and the geometry the overlay needs.

import type { ClickMode, ClickType, MouseButton } from "./settings";

export interface Step {
  /** Screen pixels in Screen mode; pixels inside the target window's client area in Window mode. */
  x: number;
  y: number;
  button: MouseButton;
  clickType: ClickType;
  /** Wait after this click before the next one. */
  delayMs: number;
}

export interface Scenario {
  id: string;
  name: string;
  mode: ClickMode;
  target: { process: string; title: string } | null;
  steps: Step[];
  /** Rounds through all steps; 0 repeats until stopped. */
  loops: number;
}

export interface ScenarioSummary {
  id: string;
  name: string;
  mode: ClickMode;
  steps: number;
}

export interface ScenarioState {
  current: Scenario;
  library: ScenarioSummary[];
}

/** The screen area the overlay covers, in physical pixels. */
export interface Frame {
  x: number;
  y: number;
  width: number;
  height: number;
  scale: number;
}

/** A window's client area on screen, in physical pixels. */
export interface ClientRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface CssPoint {
  left: number;
  top: number;
}

export const DEFAULT_DELAY_MS = 500;
export const MAX_DELAY_MS = 24 * 3_600_000;

/** Where a step sits in the overlay page (CSS pixels). */
export function stepToCss(step: Pick<Step, "x" | "y">, frame: Frame, rect: ClientRect | null): CssPoint {
  const sx = rect ? rect.x + step.x : step.x;
  const sy = rect ? rect.y + step.y : step.y;
  return { left: (sx - frame.x) / frame.scale, top: (sy - frame.y) / frame.scale };
}

/** The step coordinates for a spot in the overlay page, or null outside the target window. */
export function cssToStep(p: CssPoint, frame: Frame, rect: ClientRect | null): { x: number; y: number } | null {
  const sx = Math.round(frame.x + p.left * frame.scale);
  const sy = Math.round(frame.y + p.top * frame.scale);
  if (!rect) return { x: sx, y: sy };
  const x = sx - rect.x;
  const y = sy - rect.y;
  if (x < 0 || y < 0 || x >= rect.width || y >= rect.height) return null;
  return { x, y };
}

/** The target window's client area in overlay CSS pixels. */
export function rectToCss(rect: ClientRect, frame: Frame) {
  return {
    left: (rect.x - frame.x) / frame.scale,
    top: (rect.y - frame.y) / frame.scale,
    width: rect.width / frame.scale,
    height: rect.height / frame.scale,
  };
}

export function clampToRect(p: CssPoint, box: { left: number; top: number; width: number; height: number }): CssPoint {
  return {
    left: Math.min(box.left + box.width - 1, Math.max(box.left, p.left)),
    top: Math.min(box.top + box.height - 1, Math.max(box.top, p.top)),
  };
}

export function formatDelay(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  if (ms < 60_000) return `${+(ms / 1000).toFixed(2)} s`;
  const m = Math.floor(ms / 60_000);
  const s = +((ms % 60_000) / 1000).toFixed(1);
  return s ? `${m} min ${s} s` : `${m} min`;
}

export function roundTime(steps: Step[]): number {
  return steps.reduce((sum, s) => sum + Math.max(1, s.delayMs), 0);
}

/** Moves the step at `index` by `delta` places; returns the new order and its new index. */
export function moveStep(steps: Step[], index: number, delta: number): { steps: Step[]; index: number } {
  const to = Math.min(steps.length - 1, Math.max(0, index + delta));
  if (to === index) return { steps, index };
  const next = steps.slice();
  const [step] = next.splice(index, 1);
  next.splice(to, 0, step);
  return { steps: next, index: to };
}

export function clampDelay(value: unknown, fallback: number): number {
  const n = typeof value === "number" ? value : Number.parseInt(String(value), 10);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(MAX_DELAY_MS, Math.max(0, Math.round(n)));
}

/** How a saved scenario shows in the main window's list. */
export function summaryLabel(s: ScenarioSummary): string {
  const where = s.mode === "window" ? "Window" : "Screen";
  return `${s.name} · ${s.steps} pt · ${where}`;
}
