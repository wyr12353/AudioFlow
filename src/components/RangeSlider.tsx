import type { CSSProperties } from 'react';

interface RangeSliderProps {
  id: string;
  min: number;
  max: number;
  step?: number;
  value: number;
  disabled?: boolean;
  valueText?: string;
  onChange: (value: number) => void;
  onCommit?: (value: number) => void;
}

const SLIDER_COMMIT_KEYS = new Set([
  'ArrowLeft',
  'ArrowRight',
  'ArrowUp',
  'ArrowDown',
  'Home',
  'End',
  'PageUp',
  'PageDown',
]);

export function RangeSlider({
  id,
  min,
  max,
  step = 1,
  value,
  disabled,
  valueText,
  onChange,
  onCommit,
}: RangeSliderProps) {
  const style = {
    '--attr-min': min,
    '--attr-max': max,
    '--control-value': value,
  } as CSSProperties;

  return (
    <input
      id={id}
      type="range"
      className="af-slider"
      min={min}
      max={max}
      step={step}
      value={value}
      disabled={disabled}
      aria-valuetext={valueText}
      style={style}
      onChange={(e) => onChange(Number(e.target.value))}
      onPointerUp={(e) => onCommit?.(Number(e.currentTarget.value))}
      onPointerCancel={(e) => onCommit?.(Number(e.currentTarget.value))}
      onKeyUp={(e) => {
        if (SLIDER_COMMIT_KEYS.has(e.key)) {
          onCommit?.(Number(e.currentTarget.value));
        }
      }}
    />
  );
}
