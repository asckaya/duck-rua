type Props = { size?: number; className?: string };

export function Mark({ size = 32, className }: Props) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 36 36"
      className={className}
      aria-hidden="true"
      fill="currentColor"
    >
      <path d="M1 28 11 8h6L7 28zm9 0L20 8h6L16 28zm9 0L29 8l6 12-4 8-3-6-3 6z" />
    </svg>
  );
}

export function Waveform() {
  return (
    <svg aria-hidden="true" viewBox="0 0 112 48" width="112" height="48">
      {Array.from({ length: 27 }, (_, i) => {
        const x = (i - 13) / 13;
        const h = 1 + 20 * Math.exp(-4 * x * x) * (0.2 + 0.8 * Math.cos(i * 0.72) ** 2);
        return (
          <path
            key={i}
            d={`M${4 + i * 4} ${24 - h}v${2 * h}`}
            opacity={1 - x * x * 0.7}
            stroke="currentColor"
            strokeLinecap="round"
            strokeWidth="2"
          />
        );
      })}
    </svg>
  );
}

const contours = Array.from({ length: 28 }, (_, i) => {
  const t = i / 27;
  return `M-10 ${70 + t * 135} C210 ${-130 + 420 * t},390 ${350 - t * 50},620 ${94 + t * 120} S920 ${68 + 210 * t},1010 ${22 + 170 * t}`;
});

export function SignalBackdrop() {
  return (
    <svg aria-hidden="true" viewBox="0 0 1000 300" className="signal" preserveAspectRatio="none" fill="none">
      {contours.map((d, i) => (
        <path key={i} d={d} stroke="currentColor" strokeWidth="1.1" opacity={0.62 - i * 0.021} />
      ))}
    </svg>
  );
}
