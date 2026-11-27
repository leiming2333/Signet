import type { ReactNode } from "react";

/**
 * Animated segmented control.
 *
 * The sliding indicator is positioned by the container's `data-value` attribute
 * rather than by measuring DOM nodes, so it cannot desync from the actual state
 * and needs no layout effect. The buttons remain the only interactive elements
 * and keep `aria-pressed`, so keyboard and assistive tech are unaffected.
 *
 * The indicator is decorative (`aria-hidden`) — it conveys no information that
 * the pressed state does not already convey.
 */
export type SegmentedOption<T extends string> = {
  value: T;
  label: ReactNode;
  /** Exposed as the button's accessible name when the label is not plain text. */
  ariaLabel?: string;
  disabled?: boolean;
};

type Props<T extends string> = {
  label: string;
  value: T;
  options: Array<SegmentedOption<T>>;
  onChange: (value: T) => void;
  disabled?: boolean;
  className?: string;
};

export default function SegmentedControl<T extends string>({
  label,
  value,
  options,
  onChange,
  disabled = false,
  className,
}: Props<T>) {
  // The indicator width is `100% / count` minus padding; the index drives the
  // transform. Inline values keep this correct for any option count.
  const index = Math.max(
    0,
    options.findIndex((option) => option.value === value),
  );
  const count = Math.max(1, options.length);

  return (
    <div
      className={`segmented${className ? ` ${className}` : ""}`}
      role="group"
      aria-label={label}
      data-value={value}
      style={{ ["--segmented-index" as string]: index, ["--segmented-count" as string]: count }}
    >
      <span className="segmented-indicator" aria-hidden="true" />
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          className={option.value === value ? "active" : undefined}
          aria-pressed={option.value === value}
          aria-label={option.ariaLabel}
          disabled={disabled || option.disabled}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
