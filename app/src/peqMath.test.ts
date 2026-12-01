import { describe, expect, it } from "vitest";

import {
  buildCurvePath,
  computeBiquad,
  dbToY,
  evalBiquadDb,
  freqToX,
  xToFreq,
  yToDb,
} from "./peqMath";
import type { PeqBand } from "./types";

describe("peqMath (RBJ Audio EQ Cookbook reference vectors)", () => {
  it("matches expected gains for PK, LSC, and HSC filters at 48 kHz", () => {
    const pk: PeqBand = {
      index: 0,
      freq_hz: 1000,
      gain_db: 6.0,
      q: 1.41,
      filter_type: "pk",
    };
    const pkC = computeBiquad(pk, 48_000);
    expect(Math.abs(evalBiquadDb(pkC, 1000, 48_000) - 6.0)).toBeLessThan(0.05);
    expect(Math.abs(evalBiquadDb(pkC, 20, 48_000))).toBeLessThan(0.05);
    expect(Math.abs(evalBiquadDb(pkC, 20_000, 48_000))).toBeLessThan(0.15);

    const lsc: PeqBand = {
      index: 1,
      freq_hz: 100,
      gain_db: 6.0,
      q: 0.71,
      filter_type: "lsc",
    };
    const lscC = computeBiquad(lsc, 48_000);
    expect(Math.abs(evalBiquadDb(lscC, 20, 48_000) - 6.0)).toBeLessThan(0.25);
    expect(Math.abs(evalBiquadDb(lscC, 10_000, 48_000))).toBeLessThan(0.05);

    const hsc: PeqBand = {
      index: 2,
      freq_hz: 6000,
      gain_db: -6.0,
      q: 0.71,
      filter_type: "hsc",
    };
    const hscC = computeBiquad(hsc, 48_000);
    expect(Math.abs(evalBiquadDb(hscC, 50, 48_000))).toBeLessThan(0.05);
    expect(Math.abs(evalBiquadDb(hscC, 18_000, 48_000) + 6.0)).toBeLessThan(0.4);
  });

  it("treats zero-gain bands as unity pass-through and applies master gain offset", () => {
    const flat: PeqBand = {
      index: 0,
      freq_hz: 1000,
      gain_db: 0,
      q: 0.71,
      filter_type: "pk",
    };
    const c = computeBiquad(flat);
    expect(c).toEqual({ b0: 1, b1: 0, b2: 0, a1: 0, a2: 0 });
    expect(evalBiquadDb(c, 1000)).toBeCloseTo(0, 6);

    const { linePath, areaPath } = buildCurvePath([flat], -3.5, 0, 0, 100, 100, 10);
    const expectedY = dbToY(-3.5, 0, 100).toFixed(1);
    expect(linePath).toContain(`M0.0,${expectedY}`);
    expect(areaPath.endsWith("Z")).toBe(true);
  });

  it("round-trips log-frequency and dB SVG coordinates accurately", () => {
    const x1k = freqToX(1000, 40, 600);
    expect(xToFreq(x1k, 40, 600)).toBe(1000);

    const yPlus3 = dbToY(3.5, 20, 200);
    expect(yToDb(yPlus3, 20, 200)).toBe(3.5);
  });
});
