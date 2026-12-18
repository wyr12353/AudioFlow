import type { DriverCapabilities, FilterType, PeqBand } from '../types';

const FS = 96_000;
const MIN_FREQ = 20;
const MAX_FREQ = 20_000;
const DEFAULT_GLOBAL_GAIN_RANGE: [number, number] = [-12, 12];

export function globalGainRange(caps?: Pick<DriverCapabilities, 'globalGainRangeDb'> | null): [number, number] {
  const range = caps?.globalGainRangeDb;
  if (
    Array.isArray(range) &&
    range.length === 2 &&
    Number.isFinite(range[0]) &&
    Number.isFinite(range[1]) &&
    range[0] < range[1]
  ) {
    return range;
  }
  return DEFAULT_GLOBAL_GAIN_RANGE;
}

export function clampGlobalGainDb(
  db: number,
  caps?: Pick<DriverCapabilities, 'globalGainRangeDb'> | null,
): number {
  const [min, max] = globalGainRange(caps);
  return Math.min(max, Math.max(min, db));
}

interface BiquadCoeffs {
  b0: number;
  b1: number;
  b2: number;
  a1: number;
  a2: number;
}

function calcCoeffs(freq: number, gainDb: number, q: number, type: FilterType): BiquadCoeffs {
  if (!(freq > 0 && q > 0)) {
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

function magDbFromTrig(
  c: BiquadCoeffs,
  cos1: number,
  sin1: number,
  cos2: number,
  sin2: number,
): number {
  const numRe = c.b0 + c.b1 * cos1 + c.b2 * cos2;
  const numIm = -(c.b1 * sin1 + c.b2 * sin2);
  const denRe = 1 + c.a1 * cos1 + c.a2 * cos2;
  const denIm = -(c.a1 * sin1 + c.a2 * sin2);

  const magSq = (numRe * numRe + numIm * numIm) / Math.max(1e-18, denRe * denRe + denIm * denIm);
  return 10 * Math.log10(Math.max(1e-12, magSq));
}

function magDbAtFreq(c: BiquadCoeffs, freq: number): number {
  const w = (2 * Math.PI * freq) / FS;
  return magDbFromTrig(c, Math.cos(w), Math.sin(w), Math.cos(2 * w), Math.sin(2 * w));
}

function generateLogFreqs(points = 220): number[] {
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

// Precompute trig LUT for the 220 constant SAMPLE_FREQS (~0 trig calls during 60fps PEQ dragging)
const SAMPLE_COS1 = new Float64Array(SAMPLE_FREQS.length);
const SAMPLE_SIN1 = new Float64Array(SAMPLE_FREQS.length);
const SAMPLE_COS2 = new Float64Array(SAMPLE_FREQS.length);
const SAMPLE_SIN2 = new Float64Array(SAMPLE_FREQS.length);
for (let i = 0; i < SAMPLE_FREQS.length; i++) {
  const w = (2 * Math.PI * SAMPLE_FREQS[i]) / FS;
  SAMPLE_COS1[i] = Math.cos(w);
  SAMPLE_SIN1[i] = Math.sin(w);
  SAMPLE_COS2[i] = Math.cos(2 * w);
  SAMPLE_SIN2[i] = Math.sin(2 * w);
}

export function computeCombinedCurve(bands: PeqBand[], freqs: readonly number[] = SAMPLE_FREQS): {
  totalDb: number[];
  maxPositiveDb: number;
} {
  const activeCoeffs = bands
    .filter((b) => b.enabled && (b.filterType === 'LP' || b.filterType === 'HP' || Math.abs(b.gain) > 0.001))
    .map((b) => calcCoeffs(b.freq, b.gain, b.q, b.filterType));

  const useLut = freqs === SAMPLE_FREQS;
  let maxPositiveDb = 0;
  const totalDb = new Array<number>(freqs.length);
  for (let i = 0; i < freqs.length; i++) {
    let sum = 0;
    if (useLut) {
      const c1 = SAMPLE_COS1[i];
      const s1 = SAMPLE_SIN1[i];
      const c2 = SAMPLE_COS2[i];
      const s2 = SAMPLE_SIN2[i];
      for (let j = 0; j < activeCoeffs.length; j++) {
        sum += magDbFromTrig(activeCoeffs[j], c1, s1, c2, s2);
      }
    } else {
      const f = freqs[i];
      for (let j = 0; j < activeCoeffs.length; j++) {
        sum += magDbAtFreq(activeCoeffs[j], f);
      }
    }
    if (sum > maxPositiveDb) maxPositiveDb = sum;
    totalDb[i] = sum;
  }

  return { totalDb, maxPositiveDb };
}

/**
 * Gain (dB) contributed by a single PEQ band at an arbitrary frequency.
 * Disabled bands are always flat (0 dB), matching how they are applied on hardware.
 */
export function computeBandGainDb(band: PeqBand, freq: number): number {
  if (!band.enabled) return 0;
  return magDbAtFreq(calcCoeffs(band.freq, band.gain, band.q, band.filterType), freq);
}

export function computeSingleBandCurve(band: PeqBand, freqs: readonly number[] = SAMPLE_FREQS): number[] {
  if (!band.enabled) return new Array<number>(freqs.length).fill(0);
  const c = calcCoeffs(band.freq, band.gain, band.q, band.filterType);
  if (freqs === SAMPLE_FREQS) {
    const out = new Array<number>(freqs.length);
    for (let i = 0; i < freqs.length; i++) {
      out[i] = magDbFromTrig(c, SAMPLE_COS1[i], SAMPLE_SIN1[i], SAMPLE_COS2[i], SAMPLE_SIN2[i]);
    }
    return out;
  }
  return freqs.map((f) => magDbAtFreq(c, f));
}

export function recommendedPreampDb(
  maxPositiveDb: number,
  caps?: Pick<DriverCapabilities, 'globalGainRangeDb'> | null,
): number {
  if (maxPositiveDb <= 0.05) return 0;
  const [minGain, maxGain] = globalGainRange(caps);
  return Math.max(minGain, Math.min(maxGain, -Math.ceil(maxPositiveDb)));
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

/**
 * IEC 61672 A-weighting power weight at frequency `f` (Hz) for perceptual loudness matching.
 * Weights the human hearing midband (300 Hz–6 kHz) highest so A/B switches match perceived loudness
 * rather than simple peak headroom.
 */
function aWeightLinear(f: number): number {
  const f2 = f * f;
  const num = 12194 * 12194 * f2 * f2;
  const den =
    (f2 + 20.6 * 20.6) *
    Math.sqrt((f2 + 107.7 * 107.7) * (f2 + 737.9 * 737.9)) *
    (f2 + 12194 * 12194);
  const ra = num / Math.max(1e-18, den);
  // Normalize to 1.0 at 1 kHz (ra(1000) ≈ 0.7943)
  return Math.max(1e-6, (ra / 0.794328) ** 2);
}

const LOUDNESS_WEIGHTS: readonly number[] = SAMPLE_FREQS.map(aWeightLinear);
const LOUDNESS_WEIGHT_SUM = LOUDNESS_WEIGHTS.reduce((a, b) => a + b, 0);

/**
 * Estimates perceived loudness shift (dB) of a PEQ curve + preamp using A-weighted energy integration
 * over log-spaced bands (equivalent to pink-noise A-weighted SPL delta).
 */
export function computePerceptualLoudnessDb(bands: PeqBand[], globalGainDb: number): number {
  const { totalDb } = computeCombinedCurve(bands, SAMPLE_FREQS);
  let energy = 0;
  for (let i = 0; i < totalDb.length; i++) {
    energy += LOUDNESS_WEIGHTS[i] * Math.pow(10, (totalDb[i] + globalGainDb) / 10);
  }
  return 10 * Math.log10(Math.max(1e-12, energy / LOUDNESS_WEIGHT_SUM));
}

/**
 * Computes deviation curve (EQ'd - Target, or EQ - Target when no raw measurement is loaded)
 * centered across 100 Hz–8 kHz plus weighted RMSE in dB.
 */
export function computeDeviationCurve(
  totalEqDb: number[],
  targetDb: number[],
  measuredDb: number[] | null,
): { deviationDb: number[]; eqdDb: number[] | null; rmseDb: number } {
  const eqdDb = measuredDb ? totalEqDb.map((eq, i) => (measuredDb[i] ?? 0) + eq) : null;
  const rawDiff = totalEqDb.map((eq, i) => ((eqdDb ? eqdDb[i] : eq) - (targetDb[i] ?? 0)));

  // Mean-align within 100 Hz–8 kHz so global SPL offset doesn't distort deviation reading
  let sum = 0;
  let count = 0;
  for (let i = 0; i < SAMPLE_FREQS.length; i++) {
    const f = SAMPLE_FREQS[i];
    if (f >= 100 && f <= 8000) {
      sum += rawDiff[i];
      count++;
    }
  }
  const offset = count > 0 ? sum / count : 0;
  const deviationDb = rawDiff.map((d) => d - offset);

  let sq = 0;
  let n = 0;
  for (let i = 0; i < SAMPLE_FREQS.length; i++) {
    const f = SAMPLE_FREQS[i];
    if (f >= 20 && f <= 10000) {
      sq += deviationDb[i] * deviationDb[i];
      n++;
    }
  }
  const rmseDb = n > 0 ? Math.sqrt(sq / n) : 0;
  return { deviationDb, eqdDb, rmseDb };
}
