import type { FilterType, PeqBand } from '../types';

const FS = 96_000;
const MIN_FREQ = 20;
const MAX_FREQ = 20_000;

interface BiquadCoeffs {
  b0: number;
  b1: number;
  b2: number;
  a1: number;
  a2: number;
}

function calcCoeffs(freq: number, gainDb: number, q: number, type: FilterType): BiquadCoeffs {
  if (freq <= 0 || q <= 0) {
    return { b0: 1, b1: 0, b2: 0, a1: 0, a2: 0 };
  }
  const A = Math.pow(10, gainDb / 40);
  const w0 = (2 * Math.PI * freq) / FS;
  const sinw0 = Math.sin(w0);
  const cosw0 = Math.cos(w0);
  const alpha = sinw0 / (2 * q);

  let b0 = 1, b1 = 0, b2 = 0, a0 = 1, a1 = 0, a2 = 0;

  if (type === 'LSQ' || type === 'HSQ') {
    const inner = Math.max(0, (A + 1 / A) * (1 / q - 1) + 2);
    const shelfAlpha = (sinw0 / 2) * Math.sqrt(inner);
    const twoSqrtAAlpha = 2 * Math.sqrt(A) * shelfAlpha;
    if (type === 'LSQ') {
      b0 = A * (A + 1 - (A - 1) * cosw0 + twoSqrtAAlpha);
      b1 = 2 * A * (A - 1 - (A + 1) * cosw0);
      b2 = A * (A + 1 - (A - 1) * cosw0 - twoSqrtAAlpha);
      a0 = A + 1 + (A - 1) * cosw0 + twoSqrtAAlpha;
      a1 = -2 * (A - 1 + (A + 1) * cosw0);
      a2 = A + 1 + (A - 1) * cosw0 - twoSqrtAAlpha;
    } else {
      b0 = A * (A + 1 + (A - 1) * cosw0 + twoSqrtAAlpha);
      b1 = -2 * A * (A - 1 + (A + 1) * cosw0);
      b2 = A * (A + 1 + (A - 1) * cosw0 - twoSqrtAAlpha);
      a0 = A + 1 - (A - 1) * cosw0 + twoSqrtAAlpha;
      a1 = 2 * (A - 1 - (A + 1) * cosw0);
      a2 = A + 1 - (A - 1) * cosw0 - twoSqrtAAlpha;
    }
  } else if (type === 'LP') {
    const k = 1 - cosw0;
    b0 = k / 2;
    b1 = k;
    b2 = k / 2;
    a0 = 1 + alpha;
    a1 = -2 * cosw0;
    a2 = 1 - alpha;
  } else if (type === 'HP') {
    const k = 1 + cosw0;
    b0 = k / 2;
    b1 = -k;
    b2 = k / 2;
    a0 = 1 + alpha;
    a1 = -2 * cosw0;
    a2 = 1 - alpha;
  } else {
    b0 = 1 + alpha * A;
    b1 = -2 * cosw0;
    b2 = 1 - alpha * A;
    a0 = 1 + alpha / A;
    a1 = -2 * cosw0;
    a2 = 1 - alpha / A;
  }

  return {
    b0: b0 / a0,
    b1: b1 / a0,
    b2: b2 / a0,
    a1: a1 / a0,
    a2: a2 / a0,
  };
}

function magDbAtFreq(c: BiquadCoeffs, freq: number): number {
  const w = (2 * Math.PI * freq) / FS;
  const cos1 = Math.cos(w);
  const sin1 = Math.sin(w);
  const cos2 = Math.cos(2 * w);
  const sin2 = Math.sin(2 * w);

  const numRe = c.b0 + c.b1 * cos1 + c.b2 * cos2;
  const numIm = -(c.b1 * sin1 + c.b2 * sin2);
  const denRe = 1 + c.a1 * cos1 + c.a2 * cos2;
  const denIm = -(c.a1 * sin1 + c.a2 * sin2);

  const magSq = (numRe * numRe + numIm * numIm) / Math.max(1e-18, denRe * denRe + denIm * denIm);
  return 10 * Math.log10(Math.max(1e-12, magSq));
}

export function generateLogFreqs(points = 220): number[] {
  const out: number[] = [];
  const logMin = Math.log10(MIN_FREQ);
  const logMax = Math.log10(MAX_FREQ);
  for (let i = 0; i < points; i++) {
    const t = i / (points - 1);
    out.push(Math.pow(10, logMin + t * (logMax - logMin)));
  }
  return out;
}

export const SAMPLE_FREQS: readonly number[] = generateLogFreqs(220);

export function computeCombinedCurve(bands: PeqBand[], freqs: readonly number[] = SAMPLE_FREQS): {
  totalDb: number[];
  maxPositiveDb: number;
} {
  const activeCoeffs = bands
    .filter((b) => b.enabled && (b.filterType === 'LP' || b.filterType === 'HP' || Math.abs(b.gain) > 0.001))
    .map((b) => calcCoeffs(b.freq, b.gain, b.q, b.filterType));

  let maxPositiveDb = 0;
  const totalDb = freqs.map((f) => {
    let sum = 0;
    for (const c of activeCoeffs) {
      sum += magDbAtFreq(c, f);
    }
    if (sum > maxPositiveDb) maxPositiveDb = sum;
    return sum;
  });

  return { totalDb, maxPositiveDb };
}

export function computeSingleBandCurve(band: PeqBand, freqs: readonly number[] = SAMPLE_FREQS): number[] {
  if (!band.enabled) return freqs.map(() => 0);
  const c = calcCoeffs(band.freq, band.gain, band.q, band.filterType);
  return freqs.map((f) => magDbAtFreq(c, f));
}

export function recommendedPreampDb(maxPositiveDb: number): number {
  if (maxPositiveDb <= 0.05) return 0;
  return Math.max(-12, -Math.ceil(maxPositiveDb));
}

export function freqToNormX(freq: number): number {
  const clamped = Math.min(MAX_FREQ, Math.max(MIN_FREQ, freq));
  return (Math.log10(clamped) - Math.log10(MIN_FREQ)) / (Math.log10(MAX_FREQ) - Math.log10(MIN_FREQ));
}

export function normXToFreq(x: number): number {
  const t = Math.min(1, Math.max(0, x));
  const f = Math.pow(10, Math.log10(MIN_FREQ) + t * (Math.log10(MAX_FREQ) - Math.log10(MIN_FREQ)));
  return Math.round(f);
}
