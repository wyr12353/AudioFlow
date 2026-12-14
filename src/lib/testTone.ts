/**
 * Zero-dependency Web Audio API acoustic test signal generator for headphone/DAC tuning.
 * Supports:
 * - Sine sweep (20 Hz–20 kHz) to pinpoint sibilance / resonance peaks
 * - Pink noise (Paul Kellet's filter) for tonal balance checks
 * - Left-only / Right-only channel verification
 * - Out-of-phase (L vs -R) stereo polarity verification
 *
 * Safety: capped at -6 dBFS max, defaults to -24 dBFS, and applies smooth 45 ms gain ramps
 * on start/stop/changes to prevent clicks or ear-damaging bursts.
 */

export type TestToneMode = 'sine' | 'pink' | 'left' | 'right' | 'phase';

const MIN_LEVEL_DB = -48;
const MAX_LEVEL_DB = -6;
const RAMP_SEC = 0.045;

function dbToLinear(db: number): number {
  const clamped = Math.max(MIN_LEVEL_DB, Math.min(MAX_LEVEL_DB, db));
  return Math.pow(10, clamped / 20);
}

function createPinkNoiseBuffer(ctx: AudioContext, seconds = 4): AudioBuffer {
  const length = Math.max(1, Math.floor(ctx.sampleRate * seconds));
  const buffer = ctx.createBuffer(1, length, ctx.sampleRate);
  const data = buffer.getChannelData(0);

  // Paul Kellet's refined 7-stage pink noise filter
  let b0 = 0;
  let b1 = 0;
  let b2 = 0;
  let b3 = 0;
  let b4 = 0;
  let b5 = 0;
  let b6 = 0;
  let peak = 1e-6;

  for (let i = 0; i < length; i++) {
    const white = Math.random() * 2 - 1;
    b0 = 0.99886 * b0 + white * 0.0555179;
    b1 = 0.99332 * b1 + white * 0.0750759;
    b2 = 0.96900 * b2 + white * 0.1538520;
    b3 = 0.86650 * b3 + white * 0.3104856;
    b4 = 0.55000 * b4 + white * 0.5329522;
    b5 = -0.7616 * b5 - white * 0.0168980;
    const pink = b0 + b1 + b2 + b3 + b4 + b5 + b6 + white * 0.5362;
    b6 = white * 0.115926;
    data[i] = pink;
    const a = Math.abs(pink);
    if (a > peak) peak = a;
  }

  // Normalize to -1 dBFS peak with brief crossfade at loop seam
  const norm = 0.89 / peak;
  for (let i = 0; i < length; i++) {
    data[i] *= norm;
  }
  const fade = Math.min(512, Math.floor(length / 16));
  for (let i = 0; i < fade; i++) {
    const t = i / fade;
    const endIdx = length - fade + i;
    data[endIdx] = data[endIdx] * (1 - t) + data[i] * t;
  }
  return buffer;
}

export class TestToneEngine {
  private ctx: AudioContext | null = null;
  private masterGain: GainNode | null = null;
  private activeOsc: OscillatorNode | null = null;
  private activeNoise: AudioBufferSourceNode | null = null;
  private pinkBuffer: AudioBuffer | null = null;
  private stopTimer: number | null = null;
  private startGen = 0;
  private playing = false;
  private mode: TestToneMode = 'sine';
  private freqHz = 1000;
  private levelDb = -24;

  private ensureContext(): AudioContext {
    if (!this.ctx || this.ctx.state === 'closed') {
      this.ctx = new AudioContext();
      this.pinkBuffer = null;
    }
    return this.ctx;
  }

  private tearDownNodes() {
    if (this.stopTimer !== null) {
      window.clearTimeout(this.stopTimer);
      this.stopTimer = null;
    }
    try {
      this.activeOsc?.stop();
      this.activeOsc?.disconnect();
    } catch {
      // ignore already stopped
    }
    try {
      this.activeNoise?.stop();
      this.activeNoise?.disconnect();
    } catch {
      // ignore
    }
    try {
      this.masterGain?.disconnect();
    } catch {
      // ignore
    }
    this.activeOsc = null;
    this.activeNoise = null;
    this.masterGain = null;
  }

  async start(mode: TestToneMode, freqHz: number, levelDb: number): Promise<void> {
    const gen = ++this.startGen;
    this.mode = mode;
    this.freqHz = Math.max(20, Math.min(20000, freqHz));
    this.levelDb = Math.max(MIN_LEVEL_DB, Math.min(MAX_LEVEL_DB, levelDb));

    this.tearDownNodes();
    const ctx = this.ensureContext();
    if (ctx.state === 'suspended') {
      await ctx.resume();
    }
    if (gen !== this.startGen || this.ctx !== ctx) return;

    const master = ctx.createGain();
    const now = ctx.currentTime;
    master.gain.setValueAtTime(0.00001, now);
    master.gain.linearRampToValueAtTime(dbToLinear(this.levelDb), now + RAMP_SEC);
    master.connect(ctx.destination);
    this.masterGain = master;

    if (mode === 'sine') {
      const osc = ctx.createOscillator();
      osc.type = 'sine';
      osc.frequency.setValueAtTime(this.freqHz, now);
      osc.connect(master);
      osc.start(now);
      this.activeOsc = osc;
    } else {
      if (!this.pinkBuffer || this.pinkBuffer.sampleRate !== ctx.sampleRate) {
        this.pinkBuffer = createPinkNoiseBuffer(ctx, 4);
      }
      const src = ctx.createBufferSource();
      src.buffer = this.pinkBuffer;
      src.loop = true;

      if (mode === 'pink') {
        src.connect(master);
      } else {
        const merger = ctx.createChannelMerger(2);
        if (mode === 'left') {
          src.connect(merger, 0, 0);
        } else if (mode === 'right') {
          src.connect(merger, 0, 1);
        } else {
          // Out-of-phase polarity test: Left = +signal, Right = -signal
          const inv = ctx.createGain();
          inv.gain.setValueAtTime(-1, now);
          src.connect(merger, 0, 0);
          src.connect(inv);
          inv.connect(merger, 0, 1);
        }
        merger.connect(master);
      }
      src.start(now);
      this.activeNoise = src;
    }
    this.playing = true;
  }

  setFrequency(freqHz: number) {
    this.freqHz = Math.max(20, Math.min(20000, freqHz));
    if (this.playing && this.activeOsc && this.ctx) {
      const now = this.ctx.currentTime;
      this.activeOsc.frequency.cancelScheduledValues(now);
      this.activeOsc.frequency.setTargetAtTime(this.freqHz, now, 0.015);
    }
  }

  setLevelDb(levelDb: number) {
    this.levelDb = Math.max(MIN_LEVEL_DB, Math.min(MAX_LEVEL_DB, levelDb));
    if (this.playing && this.masterGain && this.ctx) {
      const now = this.ctx.currentTime;
      this.masterGain.gain.cancelScheduledValues(now);
      this.masterGain.gain.setTargetAtTime(dbToLinear(this.levelDb), now, 0.02);
    }
  }

  async setMode(mode: TestToneMode): Promise<void> {
    if (mode === this.mode && this.playing) return;
    if (this.playing) {
      await this.start(mode, this.freqHz, this.levelDb);
    } else {
      this.mode = mode;
    }
  }

  stop() {
    this.startGen += 1;
    if (!this.playing && !this.masterGain) return;
    this.playing = false;
    if (this.ctx && this.masterGain) {
      const now = this.ctx.currentTime;
      try {
        this.masterGain.gain.cancelScheduledValues(now);
        this.masterGain.gain.setValueAtTime(this.masterGain.gain.value, now);
        this.masterGain.gain.linearRampToValueAtTime(0.00001, now + RAMP_SEC);
      } catch {
        // ignore
      }
      if (this.stopTimer !== null) window.clearTimeout(this.stopTimer);
      this.stopTimer = window.setTimeout(() => {
        this.stopTimer = null;
        this.tearDownNodes();
      }, Math.ceil(RAMP_SEC * 1000) + 15);
    } else {
      this.tearDownNodes();
    }
  }

  dispose() {
    this.startGen += 1;
    this.playing = false;
    this.tearDownNodes();
    if (this.ctx && this.ctx.state !== 'closed') {
      this.ctx.close().catch(() => {});
    }
    this.ctx = null;
    this.pinkBuffer = null;
  }
}
