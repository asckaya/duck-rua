import { useCallback, useState } from 'react';
import type { PointerEvent as ReactPointerEvent, KeyboardEvent as ReactKeyboardEvent, RefObject } from 'react';
import { useT } from './i18n';
import { cn } from './ui';

type Props = {
  /** Which screen axis the splitter itself runs along: x = a vertical bar between panes. */
  axis: 'x' | 'y';
  /** Absolute pixels, or a share of `extentRef` (used for the two-eyed plate). */
  unit: 'px' | 'ratio';
  value: number;
  min: number;
  max: number;
  /** What a double-click and Enter return to. */
  initial: number;
  onChange: (next: number) => void;
  /** The pair of panes a ratio is measured against. */
  extentRef?: RefObject<HTMLElement | null>;
  /** Drag left/up to grow the value (splitters whose pane sits before the seam). */
  invert?: boolean;
  label: string;
  className?: string;
};

/**
 * One draggable edge, three ways in: pointer drag, arrow keys, double-click to reset.
 *
 * It is a real `separator` with a value, so a screen reader announces the size it is changing
 * instead of a mystery handle, and the keyboard path is the same arithmetic as the drag.
 */
export function Split({
  axis,
  unit,
  value,
  min,
  max,
  initial,
  onChange,
  extentRef,
  invert = false,
  label,
  className,
}: Props) {
  const t = useT();
  const [dragging, setDragging] = useState(false);

  const scale = useCallback(() => {
    if (unit === 'px') return 1;
    const element = extentRef?.current;
    const size = element ? (axis === 'x' ? element.clientWidth : element.clientHeight) : 0;
    return size > 0 ? size : 1;
  }, [axis, extentRef, unit]);

  const clamp = (next: number) => Math.min(max, Math.max(min, next));
  const direction = invert ? -1 : 1;

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const start = axis === 'x' ? event.clientX : event.clientY;
    const from = value;
    const span = scale();

    setDragging(true);
    const move = (moved: PointerEvent) => {
      const now = axis === 'x' ? moved.clientX : moved.clientY;
      onChange(clamp(from + (direction * (now - start)) / span));
    };
    const end = () => {
      setDragging(false);
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', end);
      window.removeEventListener('pointercancel', end);
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', end);
    window.addEventListener('pointercancel', end);
  };

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const step = unit === 'px' ? (event.shiftKey ? 48 : 16) : event.shiftKey ? 0.12 : 0.04;
    let next: number | null = null;
    if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') next = value - step * direction;
    else if (event.key === 'ArrowRight' || event.key === 'ArrowDown') next = value + step * direction;
    else if (event.key === 'Home') next = min;
    else if (event.key === 'End') next = max;
    else if (event.key === 'Enter' || event.key === ' ') next = initial;
    if (next === null) return;
    event.preventDefault();
    event.stopPropagation();
    onChange(clamp(next));
  };

  const shown = unit === 'px' ? Math.round(value) : Math.round(value * 100);

  return (
    <div
      style={unit === 'ratio' ? { left: `${value * 100}%` } : undefined}
      role="separator"
      tabIndex={0}
      aria-label={label}
      aria-orientation={axis === 'x' ? 'vertical' : 'horizontal'}
      aria-valuenow={shown}
      aria-valuemin={unit === 'px' ? min : Math.round(min * 100)}
      aria-valuemax={unit === 'px' ? max : Math.round(max * 100)}
      aria-valuetext={
        unit === 'px'
          ? t('{n} 像素', '{n} pixels', { n: shown })
          : t('头相机 {n}%', 'head camera {n}%', { n: shown })
      }
      title={t('拖动调整 · 方向键微调 · 双击复位', 'drag to resize · arrows to nudge · double-click to reset')}
      className={cn(
        'group relative shrink-0 touch-none',
        axis === 'x' ? 'w-[9px] cursor-col-resize' : 'h-[9px] cursor-row-resize',
        className,
      )}
      onPointerDown={onPointerDown}
      onDoubleClick={() => onChange(initial)}
      onKeyDown={onKeyDown}
    >
      <span
        aria-hidden="true"
        className={cn(
          'absolute bg-line transition-colors duration-150 group-hover:bg-pond group-focus-visible:bg-pond',
          axis === 'x' ? 'inset-y-0 left-1/2 w-px -translate-x-1/2' : 'inset-x-0 top-1/2 h-px -translate-y-1/2',
          (dragging || className?.includes('split--seam')) && 'bg-pond/50',
        )}
      />
      <span
        aria-hidden="true"
        className={cn(
          'absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 rounded-full border border-line bg-panel',
          'opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-visible:opacity-100',
          axis === 'x' ? 'h-6 w-[3px]' : 'h-[3px] w-6',
          dragging && 'opacity-100',
        )}
      />
    </div>
  );
}
