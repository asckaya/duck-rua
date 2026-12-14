import { useCallback, useEffect, useRef } from 'react';
import type { Observation } from './api';
import { useT } from './i18n';

const SCALE = 62; // px per metre — the pane is ~2.8 m wide at the default height
const TRAIL_MAX = 4000;

type Point = { x: number; y: number };

function palette() {
  const style = getComputedStyle(document.documentElement);
  const read = (name: string) => style.getPropertyValue(name).trim();
  return {
    rule: read('--color-line'),
    ink3: read('--color-ink-3'),
    ink2: read('--color-ink-2'),
    paper: read('--color-void'),
    moss: read('--color-reed'),
    rust: read('--color-rust'),
    ochre: read('--color-bill'),
    pond: read('--color-pond'),
  };
}

/**
 * The odometry frame, drawn where the duck is: 1 m grid, where it has been, which way it faces,
 * and the origin it woke up at. No compass — this frame drifts and is not magnetic, and a north
 * arrow on it would be a lie.
 */
export function MapView({ observation }: { observation: Observation | null }) {
  const t = useT();
  const wrap = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const trail = useRef<Point[]>([]);
  const previous = useRef<Point | null>(null);

  const draw = useCallback(() => {
    const box = wrap.current;
    const surface = canvas.current;
    if (!box || !surface) return;

    const width = box.clientWidth;
    const height = box.clientHeight;
    if (width < 2 || height < 2) return;

    const ratio = window.devicePixelRatio || 1;
    if (surface.width !== Math.round(width * ratio) || surface.height !== Math.round(height * ratio)) {
      surface.width = Math.round(width * ratio);
      surface.height = Math.round(height * ratio);
    }

    const ctx = surface.getContext('2d');
    if (!ctx) return;
    const tone = palette();
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, height);

    const pose = observation?.pose ?? { x: 0, y: 0, yaw: 0 };
    const cx = width / 2;
    const cy = height * 0.6;
    const sx = (x: number) => cx + (x - pose.x) * SCALE;
    const sy = (y: number) => cy - (y - pose.y) * SCALE;

    if (observation) {
      // Keep the trail while the duck walks; drop it when the frame jumps (a restart, a re-home).
      if (previous.current) {
        const jump = Math.hypot(pose.x - previous.current.x, pose.y - previous.current.y);
        if (jump > 1.5) trail.current = [];
      }
      previous.current = { x: pose.x, y: pose.y };
      const tail = trail.current[trail.current.length - 1];
      if (!tail || Math.hypot(pose.x - tail.x, pose.y - tail.y) > 0.01) {
        trail.current.push({ x: pose.x, y: pose.y });
        if (trail.current.length > TRAIL_MAX) trail.current.shift();
      }
    }

    // 1 m grid, with every fifth line darker so distance is readable without counting.
    const left = pose.x - cx / SCALE;
    const right = pose.x + (width - cx) / SCALE;
    const bottom = pose.y - (height - cy) / SCALE;
    const top = pose.y + cy / SCALE;

    ctx.lineWidth = 1;
    for (let gx = Math.floor(left); gx <= Math.ceil(right); gx += 1) {
      ctx.strokeStyle = tone.rule;
      ctx.globalAlpha = gx % 5 === 0 ? 0.9 : 0.4;
      const px = Math.round(sx(gx)) + 0.5;
      ctx.beginPath();
      ctx.moveTo(px, 0);
      ctx.lineTo(px, height);
      ctx.stroke();
    }
    for (let gy = Math.floor(bottom); gy <= Math.ceil(top); gy += 1) {
      ctx.strokeStyle = tone.rule;
      ctx.globalAlpha = gy % 5 === 0 ? 0.9 : 0.4;
      const py = Math.round(sy(gy)) + 0.5;
      ctx.beginPath();
      ctx.moveTo(0, py);
      ctx.lineTo(width, py);
      ctx.stroke();
    }
    ctx.globalAlpha = 1;

    // The map `mapd` built: occupied cells, placed by the map-to-odom transform of this instant.
    // Walls are what a person reads a map for; the free space is already the grid behind them.
    const grid = observation?.map_grid;
    if (grid && grid.pose && grid.cells && grid.res_m > 0) {
      const delta = pose.yaw - grid.pose.yaw;
      const cos = Math.cos(delta);
      const sin = Math.sin(delta);
      const cell = Math.max(grid.res_m * SCALE, 1.5);
      ctx.fillStyle = tone.ink2;
      ctx.globalAlpha = 0.55;
      for (let row = 0; row < grid.height; row += 1) {
        for (let col = 0; col < grid.width; col += 1) {
          if (grid.cells[row * grid.width + col] !== '#') continue;
          const dx = grid.origin[0] + (col + 0.5) * grid.res_m - grid.pose.x;
          const dy = grid.origin[1] + (row + 0.5) * grid.res_m - grid.pose.y;
          const wx = pose.x + cos * dx - sin * dy;
          const wy = pose.y + sin * dx + cos * dy;
          const px = sx(wx) - cell / 2;
          const py = sy(wy) - cell / 2;
          if (px < -cell || py < -cell || px > width || py > height) continue;
          ctx.fillRect(px, py, cell, cell);
        }
      }
      ctx.globalAlpha = 1;
    }

    if (!observation) return;

    // The origin: where the duck woke up, and the only fixed point in this frame.
    const hx = sx(0);
    const hy = sy(0);
    if (hx > -20 && hx < width + 20 && hy > -20 && hy < height + 20) {
      ctx.strokeStyle = tone.pond;
      ctx.globalAlpha = 0.8;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.arc(hx, hy, 3.5, 0, Math.PI * 2);
      ctx.stroke();
      ctx.beginPath();
      ctx.moveTo(hx - 6, hy);
      ctx.lineTo(hx + 6, hy);
      ctx.moveTo(hx, hy - 6);
      ctx.lineTo(hx, hy + 6);
      ctx.stroke();
      ctx.globalAlpha = 1;

      ctx.fillStyle = tone.ink3;
      ctx.font = '9px ui-monospace, "SF Mono", Menlo, monospace';
      ctx.fillText(t('原点', 'origin'), hx + 7, hy + 12);
      ctx.fillText('+x', hx + 34, hy - 4);
      ctx.fillText('+y', hx - 4, hy - 12);
    }

    if (trail.current.length > 1) {
      ctx.strokeStyle = observation?.gate.ok === false ? tone.rust : tone.moss;
      ctx.globalAlpha = 0.55;
      ctx.lineWidth = 1.6;
      ctx.lineJoin = 'round';
      ctx.beginPath();
      trail.current.forEach((point, index) => {
        const px = sx(point.x);
        const py = sy(point.y);
        if (index === 0) ctx.moveTo(px, py);
        else ctx.lineTo(px, py);
      });
      ctx.stroke();
      ctx.globalAlpha = 1;
    }

    // The duck, always dead centre.
    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(-pose.yaw);
    ctx.fillStyle = observation?.fallen ? tone.rust : tone.ochre;
    ctx.beginPath();
    ctx.moveTo(12, 0);
    ctx.lineTo(-7, 6.5);
    ctx.lineTo(-3.5, 0);
    ctx.lineTo(-7, -6.5);
    ctx.closePath();
    ctx.fill();
    ctx.strokeStyle = tone.paper;
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.restore();
  }, [observation, t]);

  useEffect(() => {
    draw();
  }, [draw]);

  useEffect(() => {
    const box = wrap.current;
    if (!box) return;
    const observer = new ResizeObserver(() => draw());
    observer.observe(box);
    return () => observer.disconnect();
  }, [draw]);

  return (
    <div className="well relative h-full w-full overflow-hidden" ref={wrap}>
      <canvas
        className="block h-full w-full"
        ref={canvas}
        aria-label={t('里程计地图', 'Odometry map')}
        role="img"
      />
      {!observation && (
        <div className="absolute inset-0 grid place-items-center text-sm text-ink-3">
          <span className="bg-well px-3 py-1 text-xs">{t('暂无里程计数据', 'No odometry data')}</span>
        </div>
      )}
    </div>
  );
}
