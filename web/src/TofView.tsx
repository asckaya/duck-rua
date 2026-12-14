/**
 * The head's 8×8 depth grid, drawn as the sensor reports it.
 *
 * Two decisions worth stating, because both are about not inventing things:
 *
 * 1. **No perspective, no "in front of the duck".** A zone is a row and a column in the sensor's
 *    own frame; turning it into a direction needs the head's forward kinematics. So the grid is
 *    drawn flat, top row = up, left column = the sensor's left, and the caption says so.
 * 2. **Three answers stay three.** A range, "nothing in range", and "measurement failed" are
 *    different facts; painting all three on one colour ramp would make a blind corner look like a
 *    very far wall.
 */
import { Grid3x3 } from 'lucide-react';
import type { Tof, TofCell } from './api';
import { useT, type TFn } from './i18n';
import { Num } from './ui';

/** Metres this close is warm, this far is pond blue; beyond the far end the colour stops moving. */
const NEAR = 0.28;
const FAR = 2.6;

function fill(cell: TofCell, t: TFn): { style: React.CSSProperties; title: string } {
  if ('m' in cell) {
    const closeness = Math.min(1, Math.max(0, 1 - (cell.m - NEAR) / (FAR - NEAR)));
    // The one warm ramp on the page: a close obstacle is the thing that matters, so it is the
    // bright end, and a far wall recedes into the same blue as everything else you can touch.
    return {
      style: { background: `hsl(${196 - 184 * closeness} 52% ${33 + 20 * closeness}%)` },
      title: `${cell.m.toFixed(2)} m`,
    };
  }
  if ('none' in cell) {
    return { style: {}, title: t('超出量程：这个格子什么都没测到', 'out of range: this cell measured nothing') };
  }
  // A failed measurement is a hole in the picture, not a very far wall: the well shows through,
  // with a hatch so it cannot be mistaken for "nothing in range".
  return {
    style: {
      background:
        'repeating-linear-gradient(45deg, color-mix(in oklab, var(--color-rust) 42%, transparent) 0 2px, transparent 2px 4px)',
    },
    title: t('测量失败（状态 {state}）', 'measurement failed (state {state})', { state: cell.failed }),
  };
}

export function TofView({ tof }: { tof: Tof | null }) {
  const t = useT();
  if (!tof || !tof.rows || !tof.cols || tof.cells.length === 0) {
    const why = tof?.unavailable
      ? tof.unavailable
      : tof && !tof.connected
        ? t('连不上 tofd（{socket}）', 'cannot reach tofd ({socket})', { socket: tof.socket })
        : t('等待深度数据', 'no frames yet');
    return (
      <div className="depth-empty mx-3 mb-3 flex min-h-0 flex-1 flex-col items-center justify-center gap-1 rounded-xl text-center">
        <Grid3x3 size={32} className="mb-2 text-ink-3" strokeWidth={1.4} />
        <p className="font-medium text-ink-2">{t('深度传感器未连接', 'head depth not attached')}</p>
        <p className="font-mono text-[10.5px] text-ink-3">{why}</p>
      </div>
    );
  }

  const cells = tof.cells;
  const nearest = tof.nearest;

  return (
    <div className="depth flex min-w-0 flex-1 flex-col gap-2 px-4 pb-3">
      <div
        className="well relative mx-auto grid aspect-square gap-[3px] rounded-lg p-[3px]"
        style={{ gridTemplateColumns: `repeat(${tof.cols}, minmax(0, 1fr))` }}
        role="img"
        aria-label={t('{rows}×{cols} 深度网格，最近 {near} 米', '{rows}×{cols} depth grid, nearest {near} m', {
          rows: tof.rows,
          cols: tof.cols,
          near: nearest ? nearest.m.toFixed(2) : t('无', 'none'),
        })}
      >
        {cells.map((cell, index) => {
          const look = fill(cell, t);
          const row = Math.floor(index / tof.cols);
          const col = index % tof.cols;
          const isNearest = nearest?.row === row && nearest?.col === col;
          const isNone = 'none' in cell;
          return (
            <div
              key={`${row}-${col}`}
              title={t('行 {row} 列 {col} · {what}', 'row {row} column {col} · {what}', {
                row,
                col,
                what: look.title,
              })}
              style={look.style}
              className={[
                'rounded-[2px]',
                isNone ? 'ring-1 ring-inset ring-line/60' : '',
                isNearest ? 'z-10 outline outline-1 outline-offset-[1px] outline-ink' : '',
              ].join(' ')}
            />
          );
        })}
      </div>

      <div className="flex items-center gap-2">
        <span className="font-mono text-[9.5px] text-ink-3">{NEAR} m</span>
        <span
          aria-hidden="true"
          className="h-1 flex-1 rounded-full"
          style={{
            background: 'linear-gradient(to right, hsl(12 52% 53%), hsl(60 52% 45%), hsl(196 52% 33%))',
          }}
        />
        <span className="font-mono text-[9.5px] text-ink-3">{FAR} m</span>
      </div>

      <p className="text-[11px] leading-relaxed text-ink-3">
        {tof.sensor && (
          <span>
            {tof.sensor} · {tof.hz} Hz ·{' '}
          </span>
        )}
        {t(
          '{rows}×{cols} 网格 · 左上为原点',
          '{rows}×{cols} raw zones · row 0 on top, column 0 on the sensor’s left',
          { rows: tof.rows, cols: tof.cols },
        )}
        {nearest ? (
          <>
            {' · '}
            {t('最近', 'nearest')} <Num className="text-ink-2">{nearest.m.toFixed(2)}</Num>
            {' m '}
            {t('（行 {row} 列 {col}）', '(row {row} column {col})', {
              row: nearest.row,
              col: nearest.col,
            })}
          </>
        ) : null}
        {tof.valid !== null ? (
          <>
            {' · '}
            <Num className="text-ink-2">{tof.valid}</Num>
            {t('/{total} 格有读数', '/{total} cells read', { total: tof.rows * tof.cols })}
          </>
        ) : null}
      </p>
    </div>
  );
}
