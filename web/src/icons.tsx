type Props = { size?: number; className?: string };

/** The duck, in profile: the one warm mark on the page. */
export function DuckMark({ size = 24, className }: Props) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 26 26"
      fill="none"
      aria-hidden="true"
      className={className}
    >
      <path
        d="M2.6 16.2c0-4.3 3.9-7.7 8.7-7.7 3.2 0 5.8 1.3 7.3 3.4l4-1.3-1.9 3.4c.5 1 .8 2.1.8 3.2 0 3.4-3.1 5.5-7.3 5.5H7.1c-2.7 0-4.5-2.4-4.5-6.5Z"
        fill="currentColor"
      />
      <circle cx="17.1" cy="12.4" r="1.05" fill="#0b0f0c" />
      <path
        d="M8.4 23.4 7.7 25M12.6 23.4l.4 1.6"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
      />
    </svg>
  );
}

/** Adjustable, not a gear: the panel's own idea, in the button that opens its settings. */
export function Sliders({ size = 16 }: Props) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.4"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <path d="M2.5 5.5h15M2.5 10h15M2.5 14.5h15" />
      <circle cx="12.5" cy="5.5" r="2" fill="var(--plate)" />
      <circle cx="7" cy="10" r="2" fill="var(--plate)" />
      <circle cx="14" cy="14.5" r="2" fill="var(--plate)" />
    </svg>
  );
}

export function Chevron({ size = 14 }: Props) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="m3.5 6 4.5 4.5L12.5 6" />
    </svg>
  );
}

export function Cross({ size = 14 }: Props) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <path d="m4 4 8 8M12 4l-8 8" />
    </svg>
  );
}

export function Mic({ size = 17 }: Props) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <rect x="7.4" y="2.4" width="5.2" height="9.4" rx="2.6" />
      <path d="M4.4 9.6a5.6 5.6 0 0 0 11.2 0M10 15.2v2.4" />
    </svg>
  );
}

export function Reticle() {
  return (
    <span className="reticle" aria-hidden="true">
      <i />
      <i />
      <i />
      <i />
    </span>
  );
}
