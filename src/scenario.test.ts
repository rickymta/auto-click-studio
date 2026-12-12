import { describe, expect, it } from "vitest";

import {
  clampDelay,
  clampToRect,
  cssToStep,
  formatDelay,
  moveStep,
  rectToCss,
  roundTime,
  stepToCss,
  summaryLabel,
  type Step,
} from "./scenario";

const step = (x: number, y: number, delayMs = 100): Step => ({ x, y, button: "left", clickType: "single", delayMs });

describe("overlay geometry", () => {
  const frame = { x: -1920, y: 0, width: 3840, height: 2160, scale: 2 };

  it("maps screen points to page pixels and back", () => {
    const css = stepToCss({ x: -1000, y: 400 }, frame, null);
    expect(css).toEqual({ left: 460, top: 200 });
    expect(cssToStep(css, frame, null)).toEqual({ x: -1000, y: 400 });
  });

  it("maps window points through the client area", () => {
    const rect = { x: -1800, y: 100, width: 800, height: 600 };
    const css = stepToCss({ x: 10, y: 20 }, frame, rect);
    expect(css).toEqual({ left: 65, top: 60 });
    expect(cssToStep(css, frame, rect)).toEqual({ x: 10, y: 20 });
    expect(rectToCss(rect, frame)).toEqual({ left: 60, top: 50, width: 400, height: 300 });
  });

  it("rejects spots outside the target window", () => {
    const rect = { x: 0, y: 0, width: 100, height: 100 };
    const f = { x: 0, y: 0, width: 1000, height: 1000, scale: 1 };
    expect(cssToStep({ left: 150, top: 10 }, f, rect)).toBeNull();
    expect(cssToStep({ left: -1, top: 10 }, f, rect)).toBeNull();
    expect(cssToStep({ left: 99, top: 99 }, f, rect)).toEqual({ x: 99, y: 99 });
  });

  it("clamps a dragged point into a box", () => {
    const box = { left: 10, top: 10, width: 100, height: 50 };
    expect(clampToRect({ left: 500, top: -5 }, box)).toEqual({ left: 109, top: 10 });
  });
});

describe("timing", () => {
  it("formats delays", () => {
    expect(formatDelay(250)).toBe("250 ms");
    expect(formatDelay(1500)).toBe("1.5 s");
    expect(formatDelay(90_000)).toBe("1 min 30 s");
    expect(formatDelay(120_000)).toBe("2 min");
  });

  it("adds up a round, counting 0 ms as 1 ms", () => {
    expect(roundTime([step(0, 0, 500), step(1, 1, 0)])).toBe(501);
  });

  it("clamps typed delays", () => {
    expect(clampDelay("750", 1)).toBe(750);
    expect(clampDelay(-3, 1)).toBe(0);
    expect(clampDelay("x", 42)).toBe(42);
  });
});

describe("moveStep", () => {
  const steps = [step(1, 1), step(2, 2), step(3, 3)];

  it("moves a step earlier or later", () => {
    expect(moveStep(steps, 2, -1)).toEqual({ steps: [steps[0], steps[2], steps[1]], index: 1 });
    expect(moveStep(steps, 0, 1).steps.map((s) => s.x)).toEqual([2, 1, 3]);
  });

  it("stays put at the ends", () => {
    expect(moveStep(steps, 0, -1)).toEqual({ steps, index: 0 });
    expect(moveStep(steps, 2, 1)).toEqual({ steps, index: 2 });
  });
});

it("labels saved scenarios", () => {
  expect(summaryLabel({ id: "a", name: "Farm", mode: "window", steps: 3 })).toBe("Farm · 3 pt · Window");
});
