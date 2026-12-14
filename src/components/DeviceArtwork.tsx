import { memo, useId } from 'react';
import type { UnifiedDevice } from '../types';

type ArtworkKind =
  | 'dongle'
  | 'desktop'
  | 'overear'
  | 'iem'
  | 'wireless'
  | 'system'
  | 'unknown';

/** Portable DAC / Bluetooth clip-on amps whose names could collide with wireless/other tokens. */
const PORTABLE_DAC_RE =
  /\b(rita\s*dsp|echo[\s-]?[ab]p?|qudelix|t71|btr\d+|up[2456]|bt10|ka\d+|ua\d+|dc0\d|dc-?elite|fc\d+|tp\d+|space(?!\s*travel)|luna|dawn|moonriver|qx13|ja11|jiezi|snowsky|allegro|chorus|s-link|jm12|nunchaku|tonfa|macchiato|macaron|alpha\s*xi1|beta\s*xi2|xp1)\b/i;

/** Wired DSP / USB-C in-ear monitors (expose HID PEQ but physically are wired IEMs). */
const WIRED_DSP_IEM_RE =
  /\b(chu\s*ii|cdsp|freedsp|rays|marigold|tanya|bunny|zero\s*ultima|tanchjim\s*(one|zero)|fission|fola|nora|origin\s*at|earphone|in-?ear|iem)\b|有线耳机|入耳/i;

/** Over-ear headphones (checked before connectivity so Bluetooth over-ears draw as over-ears). */
const OVEREAR_RE =
  /\b(maxwell|akg\s*n9|n9\s*hybrid|eh11|eh13|moondrop\s*edge|old\s*fashioned|tune\s*pro|w830\w*|headphone|headset|airpods\s*max|hd\s*[5678]\d{2}|sundara|ananda|arya|edition\s*xs|dt\s*[789]\d{2}|k70[12]|mdr-|ath-m|wh-1000|qc\s*(35|45|ultra))\b|头戴/i;

/** Desktop DAC / headphone amp stacks. */
const DESKTOP_RE =
  /\b(adi-2|rme|minidsp|2x4|ddrc|element|centaurus|desktop|dx[13579]|d[579]0|e[57]0|k(7|9|11|13|15|17|19)|eh3|eh50|h0|yba\s*p1|shanling\s*p1|xp10)\b/i;

/** Wireless TWS / neckband earphones. */
const WIRELESS_RE =
  /\b(space\s*travel|tanchjim\s*echo|rita|sova|revo|mino|edge|tws|buds|airpods|freebuds|neckband|wf-1000)\b|颈挂/i;

/** Plain Windows audio outputs (monitors, speakers, onboard S/PDIF, HDMI). */
const SYSTEM_RE =
  /\b(speaker|speakers|monitor|display|realtek|hdmi|s\/?pdif|optical|digital\s*(output|audio)|line\s*out|nvidia|amd\s*high\s*definition|high\s*definition\s*audio)\b|扬声器|显示器|数字输出|数字音频|光纤|线路输出/i;

/** Broad wired-earphone fallback (checked after over-ear & wireless). */
const GENERIC_IEM_RE = /耳机/i;

function inferArtworkKind(device: UnifiedDevice): ArtworkKind {
  const name = device.name;
  const driver = (device.capabilities?.driverName ?? '').toLowerCase();
  const hasHw = Boolean(device.capabilities) && !device.capabilities?.isSoftwareEq;

  if (OVEREAR_RE.test(name)) return 'overear';
  if (DESKTOP_RE.test(name)) return 'desktop';
  if (hasHw && PORTABLE_DAC_RE.test(name)) return 'dongle';
  if (WIRED_DSP_IEM_RE.test(name)) return 'iem';
  if (WIRELESS_RE.test(name)) return 'wireless';
  if (driver.includes('bluetooth') || driver.includes('gaia') || driver.includes('spp')) {
    return 'wireless';
  }
  if (hasHw) return 'dongle';
  if (SYSTEM_RE.test(name)) return 'system';
  if (GENERIC_IEM_RE.test(name)) return 'iem';
  return 'unknown';
}

interface DeviceArtworkProps {
  device: UnifiedDevice;
  variant?: 'card' | 'immersive';
}

export const DeviceArtwork = memo(function DeviceArtwork({
  device,
  variant = 'card',
}: DeviceArtworkProps) {
  const kind = inferArtworkKind(device);
  const uid = useId().replace(/:/g, '');
  const shortTag = device.capabilities?.driverName
    ? device.capabilities.driverName.toUpperCase()
    : 'AUDIO OUTPUT';

  const surfaceId = `${uid}-surf`;
  const accentId = `${uid}-acc`;

  return (
    <div className={`device-artwork kind-${kind} variant-${variant}`} aria-hidden="true">
      <div className="device-artwork-glow" />

      <svg viewBox="0 0 360 180" className="device-artwork-svg" fill="none">
        <defs>
          <linearGradient id={surfaceId} x1="0%" y1="0%" x2="0%" y2="100%">
            <stop offset="0%" stopColor="var(--art-body-start)" />
            <stop offset="100%" stopColor="var(--art-body-end)" />
          </linearGradient>
          <linearGradient id={accentId} x1="0%" y1="0%" x2="100%" y2="100%">
            <stop offset="0%" stopColor="var(--art-accent-start)" />
            <stop offset="100%" stopColor="var(--art-accent-end)" />
          </linearGradient>
        </defs>

        {/* Portable USB-C DAC / Amp Dongle */}
        {kind === 'dongle' && (
          <g>
            {/* Output jacks */}
            <rect x="64" y="72" width="6" height="14" rx="2" fill="var(--art-detail)" />
            <rect x="64" y="96" width="6" height="16" rx="2" fill="var(--accent)" fillOpacity="0.72" />
            {/* Main body */}
            <rect
              x="70"
              y="48"
              width="164"
              height="84"
              rx="18"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            {/* Glass window & DAC core */}
            <rect
              x="88"
              y="62"
              width="128"
              height="56"
              rx="11"
              fill="var(--art-window)"
              stroke="var(--art-window-stroke)"
              strokeWidth="1.2"
            />
            <rect
              x="134"
              y="72"
              width="36"
              height="36"
              rx="8"
              fill={`url(#${accentId})`}
              stroke="var(--accent)"
              strokeOpacity="0.58"
              strokeWidth="1.3"
            />
            <circle cx="152" cy="90" r="4.5" fill="var(--accent)" />
            {/* Pigtail cable & USB-C plug */}
            <path
              d="M 234 90 C 260 90 264 114 286 114"
              stroke="var(--art-detail)"
              strokeWidth="4.5"
              strokeLinecap="round"
            />
            <rect
              x="284"
              y="105"
              width="18"
              height="18"
              rx="5"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.4"
            />
          </g>
        )}

        {/* Desktop DAC / Headphone Amp */}
        {kind === 'desktop' && (
          <g>
            <rect
              x="46"
              y="54"
              width="268"
              height="74"
              rx="14"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            {/* Recessed OLED display */}
            <rect
              x="64"
              y="68"
              width="108"
              height="46"
              rx="8"
              fill="var(--art-window)"
              stroke="var(--art-window-stroke)"
              strokeWidth="1.2"
            />
            <path
              d="M 76 96 C 92 94 100 80 118 88 C 134 95 144 82 160 86"
              stroke="var(--accent)"
              strokeWidth="2.2"
              strokeLinecap="round"
            />
            {/* Balanced & SE outputs */}
            <circle cx="204" cy="91" r="8" stroke="var(--art-detail)" strokeWidth="1.6" />
            <circle cx="228" cy="91" r="5.5" stroke="var(--accent)" strokeOpacity="0.72" strokeWidth="1.5" />
            {/* Volume wheel */}
            <circle
              cx="276"
              cy="91"
              r="21"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            <line
              x1="276"
              y1="91"
              x2="286"
              y2="81"
              stroke="var(--accent)"
              strokeWidth="2.4"
              strokeLinecap="round"
            />
          </g>
        )}

        {/* Over-Ear Headphones */}
        {kind === 'overear' && (
          <g>
            {/* Headband arc */}
            <path
              d="M 114 96 C 114 34 246 34 246 96"
              stroke="var(--art-detail)"
              strokeWidth="7"
              strokeLinecap="round"
            />
            {/* Left & right ear cups */}
            <rect
              x="98"
              y="88"
              width="32"
              height="58"
              rx="15"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            <rect
              x="230"
              y="88"
              width="32"
              height="58"
              rx="15"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            {/* Accent acoustic bars */}
            <line x1="108" y1="106" x2="108" y2="128" stroke="var(--accent)" strokeOpacity="0.82" strokeWidth="2.6" strokeLinecap="round" />
            <line x1="252" y1="106" x2="252" y2="128" stroke="var(--accent)" strokeOpacity="0.82" strokeWidth="2.6" strokeLinecap="round" />
          </g>
        )}

        {/* Wired / DSP In-Ear Monitors */}
        {kind === 'iem' && (
          <g>
            {/* Ear-hook cables */}
            <path
              d="M 134 72 C 122 44 92 48 92 78 C 92 104 106 122 106 146"
              stroke="var(--art-detail)"
              strokeWidth="2.6"
              strokeLinecap="round"
            />
            <path
              d="M 226 72 C 238 44 268 48 268 78 C 268 104 254 122 254 146"
              stroke="var(--art-detail)"
              strokeWidth="2.6"
              strokeLinecap="round"
            />
            {/* Left ergonomic shell */}
            <path
              d="M 122 72 C 142 64 162 76 162 96 C 162 114 146 128 128 124 C 114 120 108 82 122 72 Z"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            {/* Right ergonomic shell */}
            <path
              d="M 238 72 C 218 64 198 76 198 96 C 198 114 214 128 232 124 C 246 120 252 82 238 72 Z"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            {/* Nozzle tips & faceplate dots */}
            <ellipse cx="166" cy="100" rx="5.5" ry="9" fill="var(--art-detail-soft)" />
            <ellipse cx="194" cy="100" rx="5.5" ry="9" fill="var(--art-detail-soft)" />
            <circle cx="136" cy="96" r="4.5" fill="var(--accent)" fillOpacity="0.9" />
            <circle cx="224" cy="96" r="4.5" fill="var(--accent)" fillOpacity="0.9" />
          </g>
        )}

        {/* True Wireless TWS / Bluetooth */}
        {kind === 'wireless' && (
          <g>
            {/* Charging case */}
            <rect
              x="116"
              y="46"
              width="128"
              height="92"
              rx="28"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            {/* Lid seam */}
            <path d="M 118 82 H 242" stroke="var(--art-detail-soft)" strokeWidth="1.4" />
            {/* Twin earbuds silhouette inside */}
            <circle cx="156" cy="70" r="10" fill="var(--art-window)" stroke="var(--art-stroke)" strokeWidth="1.5" />
            <rect x="153" y="80" width="6" height="22" rx="3" fill="var(--art-detail)" />
            <circle cx="204" cy="70" r="10" fill="var(--art-window)" stroke="var(--art-stroke)" strokeWidth="1.5" />
            <rect x="201" y="80" width="6" height="22" rx="3" fill="var(--art-detail)" />
            {/* Pairing LED */}
            <circle cx="180" cy="116" r="4" fill="var(--accent)" />
          </g>
        )}

        {/* System Audio / Studio Monitor */}
        {kind === 'system' && (
          <g>
            {/* Side acoustic waves */}
            <path d="M 116 74 C 108 84 108 96 116 106" stroke="var(--accent)" strokeOpacity="0.48" strokeWidth="2" strokeLinecap="round" />
            <path d="M 244 74 C 252 84 252 96 244 106" stroke="var(--accent)" strokeOpacity="0.48" strokeWidth="2" strokeLinecap="round" />
            {/* Minimal speaker cabinet */}
            <rect
              x="136"
              y="32"
              width="88"
              height="116"
              rx="18"
              fill={`url(#${surfaceId})`}
              stroke="var(--art-stroke)"
              strokeWidth="1.6"
            />
            {/* Tweeter */}
            <circle cx="180" cy="60" r="9" stroke="var(--art-detail)" strokeWidth="1.5" />
            <circle cx="180" cy="60" r="3" fill="var(--art-detail)" />
            {/* Woofer */}
            <circle cx="180" cy="108" r="24" fill="var(--art-window)" stroke="var(--art-stroke)" strokeWidth="1.6" />
            <circle cx="180" cy="108" r="9" fill={`url(#${accentId})`} stroke="var(--accent)" strokeOpacity="0.82" strokeWidth="1.6" />
          </g>
        )}

        {/* Fallback Audio Device */}
        {kind === 'unknown' && (
          <g>
            <rect x="142" y="76" width="8" height="28" rx="4" fill="var(--art-detail-soft)" />
            <rect x="159" y="60" width="8" height="60" rx="4" fill="var(--art-detail)" />
            <rect x="176" y="48" width="8" height="84" rx="4" fill="var(--accent)" fillOpacity="0.9" />
            <rect x="193" y="64" width="8" height="52" rx="4" fill="var(--art-detail)" />
            <rect x="210" y="78" width="8" height="24" rx="4" fill="var(--art-detail-soft)" />
          </g>
        )}
      </svg>

      {variant === 'card' && <span className="device-artwork-tag">{shortTag}</span>}
    </div>
  );
});
