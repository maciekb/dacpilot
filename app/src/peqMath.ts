import type { PeqBand } from "./types";

const SAMPLE_RATE = 48_000;
export const MIN_FREQ = 20;
export const MAX_FREQ = 20_000;
export const MIN_DB = -15;
export const MAX_DB = 15;

interface Biquad {
  b0: number;
  b1: number;
  b2: number;
  a1: number;
  a2: number;
}

export function computeBiquad(band: PeqBand, sampleRate = SAMPLE_RATE): Biquad {
  if (Math.abs(band.gain_db) < 1e-4) {
    return { b0: 1, b1: 0, b2: 0, a1: 0, a2: 0 };
  }
  const fc = Math.min(Math.max(band.freq_hz, 10), sampleRate * 0.49);
  const q = Math.min(Math.max(band.q, 0.1), 20);
  const A = Math.pow(10, band.gain_db / 40);
  const w0 = (2 * Math.PI * fc) / sampleRate;
  const cosW0 = Math.cos(w0);
  const sinW0 = Math.sin(w0);
  const alpha = sinW0 / (2 * q);

  let b0 = 1;
  let b1 = 0;
  let b2 = 0;
  let a0 = 1;
  let a1 = 0;
  let a2 = 0;

  if (band.filter_type === "pk") {
    b0 = 1 + alpha * A;
    b1 = -2 * cosW0;
    b2 = 1 - alpha * A;
    a0 = 1 + alpha / A;
    a1 = -2 * cosW0;
    a2 = 1 - alpha / A;
  } else if (band.filter_type === "lsc") {
    const t = 2 * Math.sqrt(A) * alpha;
    b0 = A * (A + 1 - (A - 1) * cosW0 + t);
    b1 = 2 * A * (A - 1 - (A + 1) * cosW0);
    b2 = A * (A + 1 - (A - 1) * cosW0 - t);
    a0 = A + 1 + (A - 1) * cosW0 + t;
    a1 = -2 * (A - 1 + (A + 1) * cosW0);
    a2 = A + 1 + (A - 1) * cosW0 - t;
  } else {
    const t = 2 * Math.sqrt(A) * alpha;
    b0 = A * (A + 1 + (A - 1) * cosW0 + t);
    b1 = -2 * A * (A - 1 + (A + 1) * cosW0);
    b2 = A * (A + 1 + (A - 1) * cosW0 - t);
    a0 = A + 1 - (A - 1) * cosW0 + t;
    a1 = 2 * (A - 1 - (A + 1) * cosW0);
    a2 = A + 1 - (A - 1) * cosW0 - t;
  }

  return {
    b0: b0 / a0,
    b1: b1 / a0,
    b2: b2 / a0,
    a1: a1 / a0,
    a2: a2 / a0,
  };
}

export function evalBiquadDb(c: Biquad, freqHz: number, sampleRate = SAMPLE_RATE): number {
  const w = (2 * Math.PI * freqHz) / sampleRate;
  const cosW = Math.cos(w);
  const cos2W = Math.cos(2 * w);
  const sinW = Math.sin(w);
  const sin2W = Math.sin(2 * w);

  const numRe = c.b0 + c.b1 * cosW + c.b2 * cos2W;
  const numIm = -(c.b1 * sinW + c.b2 * sin2W);
  const denRe = 1 + c.a1 * cosW + c.a2 * cos2W;
  const denIm = -(c.a1 * sinW + c.a2 * sin2W);

  const magSq = (numRe * numRe + numIm * numIm) / Math.max(denRe * denRe + denIm * denIm, 1e-24);
  return 10 * Math.log10(Math.max(magSq, 1e-24));
}

export function freqToX(freqHz: number, plotLeft: number, plotWidth: number): number {
  const clamped = Math.min(Math.max(freqHz, MIN_FREQ), MAX_FREQ);
  const t = (Math.log10(clamped) - Math.log10(MIN_FREQ)) / (Math.log10(MAX_FREQ) - Math.log10(MIN_FREQ));
  return plotLeft + t * plotWidth;
}

export function xToFreq(x: number, plotLeft: number, plotWidth: number): number {
  const t = Math.min(Math.max((x - plotLeft) / plotWidth, 0), 1);
  const logF = Math.log10(MIN_FREQ) + t * (Math.log10(MAX_FREQ) - Math.log10(MIN_FREQ));
  return Math.round(Math.pow(10, logF));
}

export function dbToY(db: number, plotTop: number, plotHeight: number): number {
  const clamped = Math.min(Math.max(db, MIN_DB), MAX_DB);
  const t = (MAX_DB - clamped) / (MAX_DB - MIN_DB);
  return plotTop + t * plotHeight;
}

export function yToDb(y: number, plotTop: number, plotHeight: number): number {
  const t = Math.min(Math.max((y - plotTop) / plotHeight, 0), 1);
  const raw = MAX_DB - t * (MAX_DB - MIN_DB);
  return Math.round(Math.min(Math.max(raw, -12), 12) * 10) / 10;
}

export function buildCurvePath(
  bands: PeqBand[],
  masterGainDb: number,
  plotLeft: number,
  plotTop: number,
  plotWidth: number,
  plotHeight: number,
  steps = 180,
): { linePath: string; areaPath: string } {
  const coeffs = bands.map((b) => computeBiquad(b));
  const zeroY = dbToY(0, plotTop, plotHeight);
  const pts: [number, number][] = [];

  for (let i = 0; i <= steps; i++) {
    const t = i / steps;
    const freq = Math.pow(10, Math.log10(MIN_FREQ) + t * (Math.log10(MAX_FREQ) - Math.log10(MIN_FREQ)));
    let db = masterGainDb;
    for (const c of coeffs) {
      db += evalBiquadDb(c, freq);
    }
    const x = plotLeft + t * plotWidth;
    const y = dbToY(db, plotTop, plotHeight);
    pts.push([x, y]);
  }

  const linePath = pts
    .map(([x, y], idx) => `${idx === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`)
    .join(" ");
  const areaPath = `${linePath} L${(plotLeft + plotWidth).toFixed(1)},${zeroY.toFixed(1)} L${plotLeft.toFixed(1)},${zeroY.toFixed(1)} Z`;
  return { linePath, areaPath };
}

export function buildSingleBandPath(
  band: PeqBand,
  plotLeft: number,
  plotTop: number,
  plotWidth: number,
  plotHeight: number,
  steps = 140,
): string {
  const c = computeBiquad(band);
  const pts: string[] = [];
  for (let i = 0; i <= steps; i++) {
    const t = i / steps;
    const freq = Math.pow(10, Math.log10(MIN_FREQ) + t * (Math.log10(MAX_FREQ) - Math.log10(MIN_FREQ)));
    const db = evalBiquadDb(c, freq);
    const x = plotLeft + t * plotWidth;
    const y = dbToY(db, plotTop, plotHeight);
    pts.push(`${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`);
  }
  return pts.join(" ");
}
