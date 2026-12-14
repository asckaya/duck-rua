/**
 * The body's own instruments, next to the depth picture: what the IMU says, what the control
 * loop is actually achieving, which joint is hottest, what the head is doing, and the three
 * lifetime counters that say how old and how battered this duck is.
 *
 * Every row is a field of the observation the tools already see, so the page cannot drift from
 * what a model would read. A `null` row is omitted rather than drawn as zero: "no IMU" and "IMU
 * says level" are different ducks.
 */
import type { Observation } from './api';
import { useT } from './i18n';
import { cn } from './ui';

function deg(value: number): string {
  return `${value >= 0 ? '+' : ''}${value.toFixed(1)}°`;
}

function metres(value: number): string {
  return `${value.toFixed(2)} m`;
}

type Row = { name: string; value: string; note?: string; warn?: boolean };

export function BodyFacts({ obs, className }: { obs: Observation | null; className?: string }) {
  const t = useT();
  if (!obs) {
    return (
      <div className={cn('grid place-items-center px-4 py-8 text-[11.5px] text-ink-3', className)}>
        {t('没有遥测', 'no telemetry')}
      </div>
    );
  }

  const rows: Row[] = [];

  if (obs.attitude) {
    const imu = obs.imu
      ? obs.imu.ready
        ? obs.imu.stale_blocks > 0
          ? t('{n} 次陈旧', '{n} stale', { n: obs.imu.stale_blocks })
          : 'ready'
        : t('未就绪', 'not ready')
      : '?';
    rows.push({
      name: t('倾斜', 'tilt'),
      value: t('俯仰 {p}　横滚 {r}', 'pitch {p}  roll {r}', {
        p: deg(obs.attitude.pitch_deg),
        r: deg(obs.attitude.roll_deg),
      }),
      note: imu,
    });
    rows.push({
      name: t('角速度', 'angular rate'),
      value: `${obs.attitude.yaw_rate >= 0 ? '+' : ''}${obs.attitude.yaw_rate.toFixed(2)} rad/s`,
      note: 'yaw',
    });
  }

  rows.push({
    name: t('控制环', 'control loop'),
    value: `${obs.loop_health.achieved_hz === null ? '?' : obs.loop_health.achieved_hz.toFixed(1)} / ${obs.loop_health.target_hz.toFixed(0)} Hz`,
    note:
      t('{n} 次超时', '{n} late', { n: obs.loop_health.missed }) +
      (obs.loop_health.last_tick_age_ms === null ? '' : ` · ${obs.loop_health.last_tick_age_ms} ms`),
  });

  if (obs.head.length > 0) {
    const named = obs.head_joints.length === obs.head.length;
    rows.push({
      name: t('头部', 'head'),
      value: obs.head
        .map(
          (angle, index) => `${named ? obs.head_joints[index] : index}\u00a0${angle >= 0 ? '+' : ''}${angle.toFixed(2)}`,
        )
        .join('  '),
      note: 'rad',
    });
  }

  if (obs.motors) {
    rows.push({ name: t('电机', 'motors'), value: `${obs.motors.max_c.toFixed(1)} °C`, note: obs.motors.hottest });
  }

  if (obs.hearing) {
    rows.push({
      name: t('听觉', 'hearing'),
      value: t('摸 {said}', 'petted {said}', { said: obs.hearing.petting ? t('是', 'yes') : t('否', 'no') }),
      note: t('{n} 声 / {v} 人声', '{n} noises / {v} voices', { n: obs.hearing.noises, v: obs.hearing.voices }),
    });
  }

  if (obs.impacts.length > 0) {
    rows.push({
      name: t('撞击', 'impacts'),
      value: obs.impacts.join('  '),
      note: t('保护标志', 'protection flags'),
    });
  }

  // Always a row: "nothing within 1.2 m" is an answer, and a row that comes and goes makes the
  // block below it look like it is describing something else.
  rows.push(
    obs.front_m === null || obs.front_m === undefined
      ? {
          name: t('正前方', 'ahead'),
          value: t('1.2 m 内无物', 'nothing within 1.2 m'),
          note: obs.gate.ok ? t('深度锥内', 'in the depth cone') : t('无遥测', 'no telemetry'),
        }
      : { name: t('正前方', 'ahead'), value: metres(obs.front_m), note: t('深度锥内', 'in the depth cone') },
  );

  if (obs.pad && obs.pad.buttons.length > 0) {
    // A button bound to a skill this duck does not have is a button that does nothing when
    // pressed, so it is marked rather than listed as if it worked.
    const said = obs.pad.buttons
      .map((button) => {
        if (button.skill === '') return `${button.button}=${t('关', 'off')}`;
        return `${button.button}=${button.skill}${button.error ? '✗' : ''}`;
      })
      .join(' ');
    const changed = obs.pad.buttons.filter((button) => button.overridden).length;
    const dead = obs.pad.buttons.filter((button) => button.error).length;
    rows.push({
      name: t('手柄', 'gamepad'),
      value: said,
      note:
        [
          changed > 0 ? t('{n} 处改动', '{n} changed', { n: changed }) : '',
          dead > 0 ? t('{n} 个空按钮', '{n} dead buttons', { n: dead }) : '',
        ]
          .filter(Boolean)
          .join(' · ') || undefined,
    });
  }

  if (obs.life) {
    rows.push({
      name: t('一生', 'lifetime'),
      value: t('{b} 次开机 · {f} 次摔', '{b} boots · {f} falls', { b: obs.life.boots, f: obs.life.falls }),
      note: `${obs.life.distance_m.toFixed(1)} m · ${(obs.life.powered_s / 3600).toFixed(1)} h`,
    });
  }

  return (
    <div className={cn('flex min-w-0 flex-col px-3 pb-3', className)}>
      {rows.map((row) => (
        <div
          key={row.name}
          className="grid grid-cols-[3.5rem_minmax(0,1fr)] items-baseline gap-x-2 border-b border-line-soft py-3 last:border-b-0"
        >
          <span className="text-xs text-ink-3">{row.name}</span>
          <span className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-1">
            <span className="[overflow-wrap:anywhere] font-mono text-xs tabular-nums text-ink-2">{row.value}</span>
            {row.note ? <span className="ml-auto font-mono text-[11px] text-ink-3">{row.note}</span> : null}
          </span>
        </div>
      ))}
      {obs.gate.ok ? null : (
        <p className="mt-2 rounded-md border border-rust/30 bg-rust/10 px-2 py-1 font-mono text-[10.5px] text-rust">
          {t('守卫：{why}', 'guard: {why}', { why: obs.gate.why ?? '' })}
        </p>
      )}
    </div>
  );
}
