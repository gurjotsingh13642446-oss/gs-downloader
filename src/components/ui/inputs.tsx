import { forwardRef, type CSSProperties, type InputHTMLAttributes, type ReactNode } from 'react';
import { ChevronDown } from 'lucide-react';
import { cx } from './primitives';

export interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
  leading?: ReactNode;
  trailing?: ReactNode;
  invalid?: boolean;
}

export const Input = forwardRef<HTMLInputElement, InputProps>(function Input(
  { leading, trailing, invalid, className, ...rest },
  ref,
) {
  return (
    <div className={cx('relative flex items-center', className)}>
      {leading ? <span className="pointer-events-none absolute left-3 flex text-fg-3">{leading}</span> : null}
      <input
        ref={ref}
        className={cx(
          'h-10 w-full rounded-[10px] border bg-surface-2 px-3 text-sm text-fg placeholder:text-fg-3 transition-colors focus:border-accent focus:bg-surface focus:outline-none disabled:opacity-60',
          leading ? 'pl-9' : undefined,
          trailing ? 'pr-10' : undefined,
          invalid ? 'border-danger' : 'border-line hover:border-line-strong',
        )}
        {...rest}
      />
      {trailing ? <span className="absolute right-2 flex items-center gap-1">{trailing}</span> : null}
    </div>
  );
});

export interface SelectOption {
  value: string;
  label: string;
  disabled?: boolean;
}

export function Select({
  value,
  onChange,
  options,
  id,
  ariaLabel,
  className,
  disabled,
}: {
  value: string;
  onChange: (value: string) => void;
  options: SelectOption[];
  id?: string;
  ariaLabel?: string;
  className?: string;
  disabled?: boolean;
}) {
  return (
    <div className={cx('relative', className)}>
      <select
        id={id}
        aria-label={ariaLabel}
        value={value}
        disabled={disabled}
        onChange={(event) => onChange(event.target.value)}
        className="h-10 w-full appearance-none rounded-[10px] border border-line bg-surface-2 pl-3 pr-9 text-sm text-fg transition-colors hover:border-line-strong focus:border-accent focus:outline-none disabled:opacity-60"
      >
        {options.map((option) => (
          <option key={option.value} value={option.value} disabled={option.disabled} className="bg-surface text-fg">
            {option.label}
          </option>
        ))}
      </select>
      <ChevronDown className="pointer-events-none absolute right-3 top-1/2 size-4 -translate-y-1/2 text-fg-3" aria-hidden />
    </div>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  description,
  disabled,
  id,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  description?: string;
  disabled?: boolean;
  id?: string;
}) {
  return (
    <div className={cx('flex items-start justify-between gap-4', disabled && 'opacity-60')}>
      <label htmlFor={id} className="min-w-0 cursor-default">
        <span className="block text-sm text-fg">{label}</span>
        {description ? <span className="mt-0.5 block text-xs leading-relaxed text-fg-3">{description}</span> : null}
      </label>
      <button
        id={id}
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        disabled={disabled}
        onClick={() => onChange(!checked)}
        className={cx('relative mt-0.5 h-6 w-11 shrink-0 rounded-full transition-colors', checked ? 'bg-accent' : 'bg-surface-3')}
      >
        <span
          className={cx('absolute left-0.5 top-0.5 size-5 rounded-full bg-white shadow-sm transition-transform', checked && 'translate-x-5')}
        />
      </button>
    </div>
  );
}

export function Slider({
  value,
  min,
  max,
  step = 1,
  onChange,
  ariaLabel,
  disabled,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (value: number) => void;
  ariaLabel: string;
  disabled?: boolean;
}) {
  const percent = max > min ? ((value - min) / (max - min)) * 100 : 0;
  return (
    <input
      type="range"
      className="gs-range"
      aria-label={ariaLabel}
      value={value}
      min={min}
      max={max}
      step={step}
      disabled={disabled}
      onChange={(event) => onChange(Number(event.target.value))}
      style={{ '--gs-range-pct': `${percent}%` } as CSSProperties}
    />
  );
}

export function Segmented<T extends string>({
  value,
  onChange,
  options,
  ariaLabel,
}: {
  value: T;
  onChange: (value: T) => void;
  options: Array<{ value: T; label: string; icon?: ReactNode }>;
  ariaLabel?: string;
}) {
  return (
    <div role="tablist" aria-label={ariaLabel} className="inline-flex rounded-[10px] border border-line bg-surface-2 p-0.5">
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          role="tab"
          aria-selected={value === option.value}
          onClick={() => onChange(option.value)}
          className={cx(
            'inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors',
            value === option.value ? 'bg-accent text-white' : 'text-fg-2 hover:text-fg',
          )}
        >
          {option.icon}
          {option.label}
        </button>
      ))}
    </div>
  );
}

export function Field({
  label,
  hint,
  htmlFor,
  children,
  className,
}: {
  label: string;
  hint?: string;
  htmlFor?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={cx('space-y-1.5', className)}>
      <label htmlFor={htmlFor} className="block text-xs font-medium text-fg-2">
        {label}
      </label>
      {children}
      {hint ? <p className="text-[11px] leading-relaxed text-fg-3">{hint}</p> : null}
    </div>
  );
}
