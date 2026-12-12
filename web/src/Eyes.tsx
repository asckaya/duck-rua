import { useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { Observation } from './api';
import { useT } from './i18n';
import { Split } from './Split';
import { Num, cn } from './ui';
import type { Camera } from './useCamera';

type Size = { w: number; h: number };

type Props = {
  head: Camera;
  sim: Camera;
  /** The daemon says there is no simulator attached; do not show a second eye at all. */
  simEnabled: boolean;
  observation: Observation | null;
  stateText: string | null;
  headShare: number;
  onHeadShare: (share: number) => void;
  /** True while the seam should sit where the two pictures' shapes put it. */
  fit: boolean;
  onManualShare: () => void;
  onExpand: (src: string, alt: string) => void;
  /** On a phone the plate is one screenful, not the whole viewport. */
  dense?: boolean;
};

/** A crosshair drawn from four hairlines: the only mark on the picture itself. */
function Crosshair() {
  return (
    <span aria-hidden="true" className="pointer-events-none absolute inset-0 z-[5]">
      <span className="absolute left-1/2 top-1/2 h-px w-3 -translate-x-[calc(100%+3px)] -translate-y-1/2 bg-ink/35" />
      <span className="absolute left-1/2 top-1/2 h-px w-3 -translate-y-1/2 translate-x-[3px] bg-ink/35" />
      <span className="absolute left-1/2 top-1/2 h-3 w-px -translate-x-1/2 -translate-y-[calc(100%+3px)] bg-ink/35" />
      <span className="absolute left-1/2 top-1/2 h-3 w-px -translate-x-1/2 translate-y-[3px] bg-ink/35" />
    </span>
  );
}

function Pane({
  title,
  camera,
  empty,
  onExpand,
  onSize,
  className,
}: {
  title: string;
  camera: Camera;
  empty: ReactNode;
  onExpand: (src: string, alt: string) => void;
  onSize?: (size: Size) => void;
  className?: string;
}) {
  const t = useT();
  const [size, setSize] = useState<Size | null>(null);
  // The stream address is used as-is; the still is kept as the first paint so the well is never
  // empty while the multipart body starts arriving.
  const src = camera.stream ?? camera.url;

  return (
    <div className={cn('relative min-w-0 overflow-hidden bg-black', className)}>
      {src ? (
        <button
          type="button"
          className="group absolute inset-0 z-10 cursor-zoom-in"
          aria-label={t('放大{title}画面', 'Enlarge the {title} view', { title })}
          onClick={() =>
            onExpand(camera.url ?? src, t('{title}画面', '{title} view', { title }))
          }
        >
          <img
            src={src}
            alt={t('{title}画面', '{title} view', { title })}
            className="h-full w-full object-cover"
            onError={camera.stream ? camera.dropStream : undefined}
            onLoad={(event) => {
              const next = {
                w: event.currentTarget.naturalWidth,
                h: event.currentTarget.naturalHeight,
              };
              setSize(next);
              onSize?.(next);
            }}
          />
          <span className="absolute inset-0 bg-transparent transition-colors duration-150 group-hover:bg-ink/[0.04]" />
        </button>
      ) : (
        <div className="absolute inset-0 grid place-items-center px-6 text-center">{empty}</div>
      )}

      <span
        className={cn(
          'pointer-events-none absolute left-2 top-2 z-20 rounded-[3px] px-1.5 py-[1px]',
          'bg-void/55 font-mono text-[9.5px] tracking-[0.06em] text-ink-2 backdrop-blur-sm',
          !src && 'opacity-50',
        )}
      >
        {title}
        {size ? ` ${size.w}×${size.h}` : ''}
      </span>
    </div>
  );
}

function Strip({ observation, stateText }: { observation: Observation | null; stateText: string | null }) {
  const t = useT();
  if (!observation) {
    return (
      <div className="flex flex-wrap items-baseline gap-x-2 rounded-lg border border-line-soft bg-panel px-2.5 py-1.5 font-mono text-[11px]">
        <span className="text-ink-2">{t('没有观测', 'no observation')}</span>
        <span className="text-ink-3">
          {stateText ?? t('agentd 还没读回这只鸭子的状态', 'agentd has not read this duck back yet')}
        </span>
      </div>
    );
  }

  const blocked = !observation.gate.ok;
  const pairs: Array<[string, string]> = [
    ['x', observation.pose.x.toFixed(3)],
    ['y', observation.pose.y.toFixed(3)],
    ['ψ', observation.pose.yaw.toFixed(2)],
    ['z', observation.trunk_height_m.toFixed(3)],
    ['v', observation.volts.toFixed(2)],
    ['%', Math.round(observation.percent).toString()],
  ];

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg border border-line-soft bg-panel px-2.5 py-1.5 font-mono text-[11px]">
      {pairs.map(([key, value]) => (
        <span key={key} className="inline-flex items-baseline gap-1">
          <span className="text-[9.5px] text-ink-3">{key}</span>
          <Num className="text-ink">{value}</Num>
        </span>
      ))}
      {blocked ? (
        <span className="ml-auto inline-flex items-baseline gap-2 rounded-[4px] bg-rust/12 px-1.5 py-0.5">
          <span className="text-rust">
            {t('拦住 · {why}', 'blocked · {why}', {
              why: observation.gate.why ?? t('未知原因', 'unknown reason'),
            })}
          </span>
          <span className="hidden text-[10px] text-ink-3 sm:inline">{observation.gate.hint ?? ''}</span>
        </span>
      ) : (
        <span className="ml-auto text-[10px] text-ink-3">
          {t('横线 = 视平线 · 长度单位 m', 'line = eye level · metres')}
        </span>
      )}
    </div>
  );
}

/**
 * The heart: the duck's own eyes and a view of the duck, on one plate.
 *
 * They are welded into a single instrument rather than two cards — a shared level line across
 * both pictures, the seam itself as the axis, and one readout under them. That is the one place
 * where "inside the duck" and "outside the duck" are on screen at the same time, and it should
 * be readable as one thing, not two.
 */
export function Eyes({
  head,
  sim,
  simEnabled,
  observation,
  stateText,
  headShare,
  onHeadShare,
  fit,
  onManualShare,
  onExpand,
  dense = false,
}: Props) {
  const t = useT();
  const plate = useRef<HTMLDivElement>(null);
  const both = simEnabled && sim.present;
  const [headSize, setHeadSize] = useState<Size | null>(null);
  const [simSize, setSimSize] = useState<Size | null>(null);

  const aspect = (size: Size | null) => (size && size.w > 0 && size.h > 0 ? size.w / size.h : null);
  const headAspect = aspect(headSize);
  const simAspect = aspect(simSize);

  // Where the seam has to be for neither picture to be letterboxed: the two widths that make
  // both panes the same height. Portrait beside 16:9 is 0.56 : 1.78, so the seam lands near a
  // quarter rather than the middle — which reads as "the alignment is wrong".
  const fitted = both && headAspect && simAspect ? headAspect / (headAspect + simAspect) : null;

  useEffect(() => {
    if (!fit || fitted === null) return;
    if (Math.abs(fitted - headShare) < 0.005) return;
    onHeadShare(fitted);
  }, [fit, fitted, headShare, onHeadShare]);

  // The plate takes the shape of its contents instead of the space left over: side by side at a
  // common height the two pictures want `headAspect + simAspect`. The duck's head camera is
  // mounted a quarter turn off, so `mediad` hands back an upright *portrait* picture (320×569);
  // a plate left at its default landscape shape would crop it, which reads as a broken camera
  // rather than as this robot's point of view.
  const shape = both ? (headAspect && simAspect ? headAspect + simAspect : 1.6) : (headAspect ?? 0.62);
  const limit = dense ? '34vh' : '36vh';

  return (
    <div className="flex min-h-0 flex-col gap-2">
      <div
        ref={plate}
        className="brackets well relative mx-auto w-full overflow-hidden rounded-panel border border-line"
        style={{
          aspectRatio: String(shape),
          maxWidth: `calc(${limit} * ${shape})`,
          maxHeight: limit,
        }}
      >
        <div
          className="grid h-full"
          style={{ gridTemplateColumns: both ? `${headShare}fr ${1 - headShare}fr` : '1fr' }}
        >
          <Pane
            title={t('头相机', 'Head camera')}
            camera={head}
            onExpand={onExpand}
            onSize={setHeadSize}
            empty={
              <>
                <b className="mb-1 block text-[12px] text-ink-2">
                  {t('没有头相机画面', 'No head camera image')}
                </b>
                <span className="block text-[10.5px] leading-relaxed text-ink-3">
                  {head.note ??
                    t('mediad 没在跑，或这台鸭子没装相机', 'mediad is not running, or this duck has no camera')}
                </span>
                <span className="block text-[10.5px] leading-relaxed text-ink-3">
                  {t(
                    '设置里的「画面来源」可以指向别的相机',
                    'The “picture source” in settings can point at another camera',
                  )}
                </span>
              </>
            }
          />
          {both && (
            <Pane
              title={t('仿真视', 'Sim view')}
              camera={sim}
              onExpand={onExpand}
              onSize={setSimSize}
              className="border-l border-line"
              empty={
                <span className="font-mono text-[10.5px] text-ink-3">{t('连线中…', 'connecting…')}</span>
              }
            />
          )}
        </div>

        {both && (
          <Split
            axis="x"
            unit="ratio"
            className="absolute inset-y-0 z-30"
            value={headShare}
            min={0.18}
            max={0.82}
            initial={headShare}
            extentRef={plate}
            label={t('头相机与仿真画面的分隔', 'Divider between the head camera and the sim view')}
            onChange={(share) => {
              onManualShare();
              onHeadShare(share);
            }}
          />
        )}

        <Crosshair />
        <div aria-hidden="true" className="pointer-events-none absolute inset-x-0 top-1/2 z-[4] h-px bg-ink/10" />
      </div>

      <Strip observation={observation} stateText={stateText} />
    </div>
  );
}
