import { useRef, type CSSProperties, type KeyboardEvent } from 'react';

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

interface SegmentedControlProps<T extends string> {
  options: SegmentedOption<T>[];
  value: T;
  ariaLabel: string;
  disabled?: boolean;
  mono?: boolean;
  onChange: (value: T) => void;
}

export function SegmentedControl<T extends string>({
  options,
  value,
  ariaLabel,
  disabled,
  mono,
  onChange,
}: SegmentedControlProps<T>) {
  const btnRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const activeIdx = options.findIndex((o) => o.value === value);
  const style = {
    '--seg-count': options.length,
    '--seg-index': Math.max(0, activeIdx),
  } as CSSProperties;

  const handleKeyDown = (e: KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (disabled || options.length === 0) return;
    let nextIdx: number | null = null;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') {
      nextIdx = (idx + 1) % options.length;
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
      nextIdx = (idx - 1 + options.length) % options.length;
    } else if (e.key === 'Home') {
      nextIdx = 0;
    } else if (e.key === 'End') {
      nextIdx = options.length - 1;
    }
    if (nextIdx !== null) {
      e.preventDefault();
      btnRefs.current[nextIdx]?.focus();
      const target = options[nextIdx];
      if (target && target.value !== value) {
        onChange(target.value);
      }
    }
  };

  return (
    <div className="segmented" role="radiogroup" aria-label={ariaLabel} style={style}>
      {activeIdx >= 0 && <span className="segmented-thumb" aria-hidden="true" />}
      {options.map((opt, idx) => {
        const isActive = opt.value === value;
        const tabIndex = activeIdx >= 0 ? (isActive ? 0 : -1) : idx === 0 ? 0 : -1;
        return (
          <button
            key={opt.value}
            ref={(el) => {
              btnRefs.current[idx] = el;
            }}
            type="button"
            role="radio"
            aria-checked={isActive}
            tabIndex={disabled ? -1 : tabIndex}
            className={`segmented-btn ${mono ? 'mono' : ''} ${isActive ? 'active' : ''}`}
            disabled={disabled}
            onKeyDown={(e) => handleKeyDown(e, idx)}
            onClick={() => {
              if (!isActive) onChange(opt.value);
            }}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}
