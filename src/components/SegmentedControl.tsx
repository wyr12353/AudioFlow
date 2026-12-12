import type { CSSProperties } from 'react';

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
  const activeIdx = options.findIndex((o) => o.value === value);
  const style = {
    '--seg-count': options.length,
    '--seg-index': Math.max(0, activeIdx),
  } as CSSProperties;

  return (
    <div className="segmented" role="group" aria-label={ariaLabel} style={style}>
      {activeIdx >= 0 && <span className="segmented-thumb" aria-hidden="true" />}
      {options.map((opt) => {
        const isActive = opt.value === value;
        return (
          <button
            key={opt.value}
            type="button"
            className={`segmented-btn ${mono ? 'mono' : ''} ${isActive ? 'active' : ''}`}
            disabled={disabled}
            aria-pressed={isActive}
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
