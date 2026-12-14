import {
  computeCombinedCurve,
  computeDeviationCurve,
  freqToNormX,
  SAMPLE_FREQS,
} from './biquad';
import type { CurveOverlayData, PeqBand } from '../types';

export interface ShareCardOptions {
  deviceName: string;
  subtitle: string;
  preampDb: number;
  bands: PeqBand[];
  overlay: CurveOverlayData | null;
  viewMode: 'response' | 'deviation';
  theme: 'dark' | 'light';
}

const GRID_FREQS = [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000];
const GRID_DBS = [12, 6, 0, -6, -12];

function beginRoundRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, r);
}

/**
 * Renders a crisp 1600×N HiDPI audiophile share card (device name, FR chart, optional target/deviation
 * overlay, and full PEQ band parameter table) to PNG bytes.
 */
export async function renderShareCardPng(opts: ShareCardOptions): Promise<Uint8Array> {
  const activeBands = opts.bands.filter((b) => b.enabled && (b.filterType === 'LP' || b.filterType === 'HP' || Math.abs(b.gain) >= 0.01));
  const tableBands = activeBands.length > 0 ? activeBands : opts.bands.slice(0, 10);
  const cols = tableBands.length > 10 ? 2 : 1;
  const rows = Math.ceil(tableBands.length / cols);

  const W = 1600;
  const headerH = 112;
  const chartH = 440;
  const tableHeaderH = 44;
  const rowH = 38;
  const footerH = 64;
  const H = headerH + chartH + 28 + tableHeaderH + rows * rowH + footerH + 36;

  const canvas = document.createElement('canvas');
  canvas.width = W;
  canvas.height = H;
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('Canvas 2D context unavailable');

  const isDark = opts.theme === 'dark';
  const pal = isDark
    ? {
        bg: '#13161b',
        card: '#1b1f27',
        border: '#2c3340',
        grid: '#252b36',
        gridZero: '#434d61',
        text: '#eef2f7',
        muted: '#94a0b5',
        accent: '#4f8cff',
        target: '#f59e0b',
        raw: '#64748b',
        eqd: '#34d399',
        pillBg: '#232a36',
      }
    : {
        bg: '#eef2f7',
        card: '#ffffff',
        border: '#d6dde8',
        grid: '#e5ebf3',
        gridZero: '#98a6bd',
        text: '#141923',
        muted: '#5e6b82',
        accent: '#2563eb',
        target: '#d97706',
        raw: '#94a3b8',
        eqd: '#059669',
        pillBg: '#edf2fb',
      };

  // Canvas background
  ctx.fillStyle = pal.bg;
  ctx.fillRect(0, 0, W, H);

  // Outer card frame
  const pad = 28;
  beginRoundRect(ctx, pad, pad, W - pad * 2, H - pad * 2, 20);
  ctx.fillStyle = pal.card;
  ctx.fill();
  ctx.strokeStyle = pal.border;
  ctx.lineWidth = 2;
  ctx.stroke();

  // Header
  const innerX = pad + 36;
  const innerW = W - (pad + 36) * 2;
  ctx.fillStyle = pal.accent;
  beginRoundRect(ctx, innerX, pad + 28, 12, 46, 6);
  ctx.fill();

  ctx.fillStyle = pal.text;
  ctx.font = '700 32px "Segoe UI", system-ui, sans-serif';
  ctx.fillText(opts.deviceName, innerX + 26, pad + 56);

  ctx.fillStyle = pal.muted;
  ctx.font = '500 18px "Segoe UI", system-ui, sans-serif';
  const subText = opts.overlay
    ? `${opts.subtitle}  ·  ${opts.viewMode === 'deviation' ? 'Deviation vs ' : 'Target: '}${opts.overlay.targetLabel}`
    : opts.subtitle;
  ctx.fillText(subText, innerX + 26, pad + 84);

  // Preamp + band count pill on right
  const { totalDb } = computeCombinedCurve(opts.bands);
  const devStats = opts.overlay
    ? computeDeviationCurve(totalDb, opts.overlay.targetDb, opts.overlay.measuredDb)
    : null;

  const badgeText =
    `Preamp ${opts.preampDb > 0 ? `+${opts.preampDb.toFixed(1)}` : opts.preampDb.toFixed(1)} dB` +
    (devStats ? `  ·  RMSE ${devStats.rmseDb.toFixed(2)} dB` : '') +
    `  ·  ${activeBands.length}/${opts.bands.length} Bands`;
  ctx.font = '600 17px "Cascadia Code", "Consolas", monospace';
  const badgeW = ctx.measureText(badgeText).width + 32;
  beginRoundRect(ctx, innerX + innerW - badgeW, pad + 34, badgeW, 38, 10);
  ctx.fillStyle = pal.pillBg;
  ctx.fill();
  ctx.fillStyle = pal.text;
  ctx.fillText(badgeText, innerX + innerW - badgeW + 16, pad + 59);

  // Chart area
  const chartX = innerX;
  const chartY = pad + headerH;
  const plotL = chartX + 58;
  const plotR = chartX + innerW - 22;
  const plotT = chartY + 26;
  const plotB = chartY + chartH - 42;
  const plotW = plotR - plotL;
  const plotH = plotB - plotT;

  beginRoundRect(ctx, chartX, chartY, innerW, chartH, 14);
  ctx.fillStyle = pal.bg;
  ctx.fill();
  ctx.strokeStyle = pal.border;
  ctx.lineWidth = 1.5;
  ctx.stroke();

  const dbRange = 12;
  const fx = (f: number) => plotL + freqToNormX(f) * plotW;
  const fy = (db: number) =>
    plotT + ((dbRange - Math.max(-dbRange, Math.min(dbRange, db))) / (2 * dbRange)) * plotH;

  // Vertical log grid
  ctx.font = '500 15px "Cascadia Code", "Consolas", monospace';
  ctx.textAlign = 'center';
  for (const f of GRID_FREQS) {
    const x = fx(f);
    ctx.strokeStyle = pal.grid;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(x, plotT);
    ctx.lineTo(x, plotB);
    ctx.stroke();
    ctx.fillStyle = pal.muted;
    ctx.fillText(f >= 1000 ? `${f / 1000}k` : String(f), x, plotB + 24);
  }

  // Horizontal dB grid
  ctx.textAlign = 'right';
  for (const db of GRID_DBS) {
    const y = fy(db);
    ctx.strokeStyle = db === 0 ? pal.gridZero : pal.grid;
    ctx.lineWidth = db === 0 ? 1.8 : 1;
    ctx.setLineDash(db === 0 ? [] : [5, 5]);
    ctx.beginPath();
    ctx.moveTo(plotL, y);
    ctx.lineTo(plotR, y);
    ctx.stroke();
    ctx.fillStyle = pal.muted;
    ctx.fillText(db > 0 ? `+${db}` : String(db), plotL - 12, y + 5);
  }
  ctx.setLineDash([]);
  ctx.textAlign = 'left';

  const drawCurve = (vals: number[], color: string, width: number, dash: number[] = []) => {
    ctx.save();
    ctx.strokeStyle = color;
    ctx.lineWidth = width;
    ctx.lineJoin = 'round';
    ctx.lineCap = 'round';
    ctx.setLineDash(dash);
    ctx.beginPath();
    for (let i = 0; i < SAMPLE_FREQS.length; i++) {
      const x = fx(SAMPLE_FREQS[i]);
      const y = fy(vals[i] ?? 0);
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.stroke();
    ctx.restore();
  };

  if (opts.viewMode === 'deviation' && devStats) {
    // ±1 dB tolerance band
    ctx.fillStyle = isDark ? 'rgba(52, 211, 153, 0.08)' : 'rgba(5, 150, 105, 0.08)';
    ctx.fillRect(plotL, fy(1), plotW, fy(-1) - fy(1));
    drawCurve(devStats.deviationDb, pal.eqd, 3.2);
  } else {
    if (opts.overlay?.measuredDb) {
      drawCurve(opts.overlay.measuredDb, pal.raw, 2, [6, 5]);
    }
    if (opts.overlay) {
      drawCurve(opts.overlay.targetDb, pal.target, 2.2, [8, 4]);
    }
    if (devStats?.eqdDb) {
      drawCurve(devStats.eqdDb, pal.eqd, 2.8);
    }
    drawCurve(totalDb, pal.accent, 3.4);

    // Band control dots
    for (const b of activeBands) {
      const cx = fx(b.freq);
      const cy = fy(b.filterType === 'LP' || b.filterType === 'HP' ? 0 : b.gain);
      ctx.beginPath();
      ctx.arc(cx, cy, 11, 0, Math.PI * 2);
      ctx.fillStyle = pal.accent;
      ctx.fill();
      ctx.strokeStyle = pal.card;
      ctx.lineWidth = 2;
      ctx.stroke();
      ctx.fillStyle = '#ffffff';
      ctx.font = '700 12px "Cascadia Code", "Consolas", monospace';
      ctx.textAlign = 'center';
      ctx.fillText(String(b.index + 1), cx, cy + 4.5);
    }
    ctx.textAlign = 'left';
  }

  // Band parameter table
  const tableTop = chartY + chartH + 28;
  const colW = cols === 2 ? (innerW - 28) / 2 : innerW;

  for (let c = 0; c < cols; c++) {
    const cx = innerX + c * (colW + 28);
    beginRoundRect(ctx, cx, tableTop, colW, tableHeaderH, 8);
    ctx.fillStyle = pal.pillBg;
    ctx.fill();

    ctx.fillStyle = pal.muted;
    ctx.font = '600 15px "Segoe UI", system-ui, sans-serif';
    ctx.fillText('#', cx + 18, tableTop + 28);
    ctx.fillText('Type', cx + 74, tableTop + 28);
    ctx.fillText('Frequency', cx + 180, tableTop + 28);
    ctx.fillText('Gain', cx + colW * 0.58, tableTop + 28);
    ctx.fillText('Q', cx + colW * 0.82, tableTop + 28);
  }

  ctx.font = '500 16px "Cascadia Code", "Consolas", monospace';
  tableBands.forEach((b, idx) => {
    const c = Math.floor(idx / rows);
    const r = idx % rows;
    const cx = innerX + c * (colW + 28);
    const ry = tableTop + tableHeaderH + r * rowH;

    if (r % 2 === 1) {
      ctx.fillStyle = isDark ? 'rgba(255,255,255,0.025)' : 'rgba(0,0,0,0.025)';
      ctx.fillRect(cx, ry, colW, rowH);
    }

    ctx.fillStyle = b.enabled ? pal.text : pal.muted;
    ctx.fillText(String(b.index + 1).padStart(2, '0'), cx + 18, ry + 25);
    ctx.fillText(b.filterType, cx + 74, ry + 25);
    ctx.fillText(`${Math.round(b.freq)} Hz`, cx + 180, ry + 25);
    const gainStr = `${b.gain > 0 ? '+' : ''}${b.gain.toFixed(2)} dB`;
    ctx.fillStyle = b.gain > 0.05 ? pal.accent : b.gain < -0.05 ? pal.target : pal.muted;
    ctx.fillText(gainStr, cx + colW * 0.58, ry + 25);
    ctx.fillStyle = b.enabled ? pal.text : pal.muted;
    ctx.fillText(b.q.toFixed(2), cx + colW * 0.82, ry + 25);
  });

  // Footer watermark
  const footerY = H - pad - 22;
  ctx.fillStyle = pal.muted;
  ctx.font = '500 15px "Segoe UI", system-ui, sans-serif';
  ctx.fillText('AudioFlow · Multi-Brand DAC & Parametric EQ Control Center', innerX, footerY);
  ctx.textAlign = 'right';
  const now = new Date();
  const localDate = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`;
  ctx.fillText(localDate, innerX + innerW, footerY);

  const blob = await new Promise<Blob>((resolve, reject) => {
    canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('Failed to encode PNG'))), 'image/png');
  });
  return new Uint8Array(await blob.arrayBuffer());
}
