import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  clampGlobalGainDb,
  computeBandGainDb,
  computeCombinedCurve,
  computePerceptualLoudnessDb,
  freqToNormX,
  globalGainRange,
  normXToFreq,
  recommendedPreampDb,
} from '../src/lib/biquad.ts';
import type { PeqBand } from '../src/types.ts';

function band(partial: Partial<PeqBand> & { index: number }): PeqBand {
  return {
    enabled: true,
    filterType: 'PK',
    freq: 1000,
    gain: 0,
    q: 1.0,
    ...partial,
  };
}

describe('biquad frequency response & loudness math', () => {
  it('uses capability-specific global gain ranges and safe fallbacks', () => {
    assert.deepEqual(globalGainRange(undefined), [-12, 12]);
    assert.deepEqual(globalGainRange({ globalGainRangeDb: null }), [-12, 12]);
    assert.deepEqual(globalGainRange({ globalGainRangeDb: [3, 3] }), [-12, 12]);
    assert.deepEqual(globalGainRange({ globalGainRangeDb: [-30, 3] }), [-30, 3]);
    assert.equal(clampGlobalGainDb(-40, { globalGainRangeDb: [-30, 3] }), -30);
    assert.equal(clampGlobalGainDb(8, { globalGainRangeDb: [-30, 3] }), 3);
    assert.equal(clampGlobalGainDb(4, undefined), 4);
    assert.equal(recommendedPreampDb(18.2, { globalGainRangeDb: [-30, 3] }), -19);
    assert.equal(recommendedPreampDb(18.2, null), -12);
  });

  it('roundtrips log-frequency axis coordinates accurately', () => {
    for (const f of [20, 63, 250, 1000, 4000, 12000, 20000]) {
      const x = freqToNormX(f);
      assert.ok(x >= 0 && x <= 1, `normalized x out of bounds for ${f} Hz`);
      const back = normXToFreq(x);
      assert.ok(Math.abs(back - f) / f < 1e-6, `roundtrip mismatch for ${f} Hz: got ${back}`);
    }
  });

  it('computes accurate peaking gain at center frequency and 0 dB when disabled', () => {
    const pk = band({ index: 0, filterType: 'PK', freq: 1000, gain: 6.0, q: 1.41 });
    assert.ok(Math.abs(computeBandGainDb(pk, 1000) - 6.0) < 0.05);
    assert.ok(Math.abs(computeBandGainDb(pk, 20)) < 0.25);

    const disabled = { ...pk, enabled: false };
    assert.equal(computeBandGainDb(disabled, 1000), 0);
  });

  it('computes shelves and low-pass / high-pass responses monotonically', () => {
    const lsq = band({ index: 0, filterType: 'LSQ', freq: 120, gain: 4.5, q: 0.707 });
    assert.ok(computeBandGainDb(lsq, 25) > 4.0);
    assert.ok(Math.abs(computeBandGainDb(lsq, 10000)) < 0.15);

    const hsq = band({ index: 1, filterType: 'HSQ', freq: 6000, gain: -3.5, q: 0.707 });
    assert.ok(computeBandGainDb(hsq, 18000) < -3.0);
    assert.ok(Math.abs(computeBandGainDb(hsq, 50)) < 0.15);

    const lp = band({ index: 2, filterType: 'LP', freq: 1000, gain: 0, q: 0.707 });
    assert.ok(computeBandGainDb(lp, 100) > -0.2);
    assert.ok(computeBandGainDb(lp, 10000) < -20);

    const hp = band({ index: 3, filterType: 'HP', freq: 200, gain: 0, q: 0.707 });
    assert.ok(computeBandGainDb(hp, 2000) > -0.2);
    assert.ok(computeBandGainDb(hp, 20) < -20);
  });

  it('computes combined curve peak and safe negative preamp recommendation', () => {
    const bands = [
      band({ index: 0, freq: 100, gain: 4.0, q: 1.0 }),
      band({ index: 1, freq: 3000, gain: 5.5, q: 2.0 }),
    ];
    const curve = computeCombinedCurve(bands);
    assert.ok(curve.maxPositiveDb >= 5.4 && curve.maxPositiveDb <= 5.7);
    const preamp = recommendedPreampDb(curve.maxPositiveDb);
    assert.ok(preamp <= -5.5 && preamp >= -6.5);
    assert.equal(recommendedPreampDb(0), 0);
  });

  it('handles degenerate Q / frequency inputs without producing NaN or Infinity', () => {
    const extreme = band({ index: 0, filterType: 'PK', freq: 0, gain: 12, q: 0 });
    const g = computeBandGainDb(extreme, 1000);
    assert.ok(Number.isFinite(g));

    const l = computePerceptualLoudnessDb([extreme], 0);
    assert.ok(Number.isFinite(l));
  });

  it('reflects global gain linearly in perceptual loudness estimate', () => {
    const flat = [band({ index: 0, gain: 0 })];
    const l0 = computePerceptualLoudnessDb(flat, 0);
    const lMinus3 = computePerceptualLoudnessDb(flat, -3);
    assert.ok(Math.abs(lMinus3 - (l0 - 3)) < 1e-6);
  });
});
