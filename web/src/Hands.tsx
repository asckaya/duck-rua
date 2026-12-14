import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent } from 'react';
import type { Observation, Sound } from './api';
import type { Dir } from './useTeleop';
import { useT } from './i18n';
import { Button, Chip, cn } from './ui';

type Props = {
  observation: Observation | null;
  skills: string[];
  sounds: Sound[];
  held: Dir[];
  press: (dir: Dir, token: string) => void;
  release: (token: string) => void;
  onSkill: (skill: string) => void;
  onSound: (sound: Sound) => void;
  onWake: () => void;
};

function PadKey({
  dir,
  keyName,
  caption,
  held,
  press,
  release,
}: {
  dir: Dir;
  keyName: string;
  caption: string;
  held: Dir[];
  press: (dir: Dir, token: string) => void;
  release: (token: string) => void;
}) {
  const t = useT();
  const token = `pad:${dir}`;
  const down = (event: ReactPointerEvent<HTMLButtonElement>) => {
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    press(dir, token);
  };
  const up = () => release(token);
  const keyDown = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (event.key !== ' ' && event.key !== 'Enter') return;
    event.preventDefault();
    press(dir, `btn:${dir}`);
  };
  const keyUp = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (event.key === ' ' || event.key === 'Enter') release(`btn:${dir}`);
  };

  const active = held.includes(dir);

  return (
    <button
      type="button"
      aria-pressed={active}
      aria-label={`${caption} ${keyName}`}
      title={t('{caption} · 按住 {key}', '{caption} · hold {key}', { caption, key: keyName })}
      onPointerDown={down}
      onPointerUp={up}
      onPointerCancel={up}
      onLostPointerCapture={up}
      onKeyDown={keyDown}
      onKeyUp={keyUp}
      onBlur={() => release(`btn:${dir}`)}
      onContextMenu={(event) => event.preventDefault()}
      className={cn(
        'group relative flex h-10 w-11 touch-none select-none flex-col items-center justify-center gap-px rounded-lg border sm:h-11 sm:w-12',
        'transition-[background-color,border-color,transform] duration-100',
        'border-line bg-raise text-ink-2 hover:border-ink-3 hover:text-ink active:translate-y-px',
        active && 'border-pond/70 bg-pond/20 text-pond shadow-[0_0_0_1px] shadow-pond/30',
      )}
    >
      <span className="font-mono text-[12px] leading-none">{keyName}</span>
      <span className="text-[9px] leading-none tracking-[0.02em] opacity-55">{caption}</span>
    </button>
  );
}

/** The pad is both a legend for the keyboard and a thing a thumb can drive at 380 px. */
export function Hands({
  observation,
  skills,
  sounds,
  held,
  press,
  release,
  onSkill,
  onSound,
  onWake,
}: Props) {
  const t = useT();
  const driving = observation?.driving;
  const limited = driving?.limited_by ?? [];

  return (
    <div className="flex flex-col gap-3 p-3">
      <div className="flex items-stretch gap-3">
        <div
          className="grid shrink-0 grid-cols-3 content-start gap-1.5 self-center"
          role="group"
          aria-label={t('驾驶', 'Driving')}
        >
          <PadKey dir="ccw" keyName="Q" caption={t('左转', 'left')} held={held} press={press} release={release} />
          <PadKey dir="fwd" keyName="W" caption={t('前进', 'ahead')} held={held} press={press} release={release} />
          <PadKey dir="cw" keyName="E" caption={t('右转', 'right')} held={held} press={press} release={release} />
          <PadKey dir="left" keyName="A" caption={t('左移', 'strafe L')} held={held} press={press} release={release} />
          <PadKey dir="back" keyName="S" caption={t('后退', 'back')} held={held} press={press} release={release} />
          <PadKey dir="right" keyName="D" caption={t('右移', 'strafe R')} held={held} press={press} release={release} />
        </div>

        <div className="flex min-w-0 flex-1 flex-col gap-2.5">
          <div className="flex min-w-0 flex-col gap-1.5">
            <span className="text-[10px] uppercase tracking-[0.14em] text-ink-3">{t('身体', 'body')}</span>
            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                variant="accent"
                size="sm"
                onClick={onWake}
                title={t('settle wake · 上电并回到 home', 'settle wake · power up and home it')}
              >
                {t('站起来', 'stand up')}
              </Button>
              <span className="font-mono text-[10px] text-ink-3">
                {observation?.driving
                  ? t('策略在跑', 'policy driving')
                  : t('没站起来就点这里', 'nothing driving? press here')}
              </span>
            </div>
          </div>

          <div className="flex min-w-0 flex-col gap-1.5">
            <span className="text-[10px] uppercase tracking-[0.14em] text-ink-3">{t('技能', 'skills')}</span>
            <div className="flex flex-wrap gap-1.5">
              {skills.length > 0 ? (
                skills.map((skill) => (
                  <Chip key={skill} title={`act · ${skill}`} onClick={() => onSkill(skill)}>
                    {skill}
                  </Chip>
                ))
              ) : (
                <span className="font-mono text-[10.5px] text-ink-3">{t('没有技能', 'no skills')}</span>
              )}
            </div>
          </div>

          <div className="flex min-w-0 flex-col gap-1.5">
            <span className="text-[10px] uppercase tracking-[0.14em] text-ink-3">{t('声音', 'sounds')}</span>
            <div className="flex flex-wrap gap-1.5">
              {sounds.length > 0 ? (
                sounds.map((sound) => (
                  <Chip
                    key={sound.label + sound.name}
                    title={`${sound.name} ${JSON.stringify(sound.args ?? {})}`}
                    onClick={() => onSound(sound)}
                    className="text-bill/80 hover:border-bill/60 hover:text-bill"
                  >
                    {sound.label || sound.name}
                  </Chip>
                ))
              ) : (
                <span className="font-mono text-[10.5px] text-ink-3">{t('没有声音', 'no sounds')}</span>
              )}
            </div>
          </div>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-line-soft pt-2 font-mono text-[10px] text-ink-3">
        <span>
          {t('来源', 'source')}{' '}
          <span className={driving?.source ? 'text-ink-2' : ''}>
            {driving?.source ?? t('无人', 'nobody')}
          </span>
        </span>
        {held.length > 0 && (
          <span className="inline-flex items-center gap-1 text-pond">
            <span className="size-1 rounded-full bg-pond" />
            {t('键盘在开', 'keyboard held')}
          </span>
        )}
        {driving?.pad && <span className="text-bill">{t('手柄接管中', 'gamepad has it')}</span>}
        {limited.length > 0 && (
          <span>
            {t('限速', 'limit')} <span className="text-ink-2">{limited.join(' ')}</span>
          </span>
        )}
        <span className="ml-auto">{t('松开即停', 'release to stop')}</span>
      </div>
    </div>
  );
}
