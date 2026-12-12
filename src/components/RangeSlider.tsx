import type { CSSProperties } from 'react';

interface RangeSliderProps {
  id: string;
  min: number;
  max: number;
  step?: number;
  value: number;
  disabled?: boolean;
  ariaLabel?: string;
  valueText?: string;
  className?: string;
  onChange: (value: number) => void;
  onCommit?: (value: number) => void;
}

export function RangeSlider({
  id,
  min,
  max,
  step = 1,
  value,
  disabled,
  ariaLabel,
  valueText,
  className,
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
      className={className ? `af-slider ${className}` : 'af-slider'}
      min={min}
      max={max}
      step={step}
      value={value}
      disabled={disabled}
      aria-label={ariaLabel}
      aria-valuetext={valueText}
      style={style}
      onChange={(e) => onChange(Number(e.target.value))}
      onPointerUp={(e) => onCommit?.(Number(e.currentTarget.value))}
      onKeyUp={(e) => onCommit?.(Number(e.currentTarget.value))}
    />
  );
}
