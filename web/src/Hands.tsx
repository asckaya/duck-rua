import {
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  RotateCcw,
  RotateCw,
  Music2,
  Layers,
  Power,
  ChevronDown,
  Play,
  type LucideIcon,
} from 'lucide-react';
import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent } from 'react';
import type { Observation, Sound } from './api';
import type { Dir } from './useTeleop';
import { useT } from './i18n';
import { useState } from 'react';
import { Button } from './ui';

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
    if (!event.repeat) press(dir, `btn:${dir}`);
  };
  const keyUp = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (event.key === ' ' || event.key === 'Enter') release(`btn:${dir}`);
  };

  const active = held.includes(dir);
  const Icon = { ccw: RotateCcw, cw: RotateCw, fwd: ArrowUp, back: ArrowDown, left: ArrowLeft, right: ArrowRight }[
    dir
  ];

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
      className="drive-key touch-none select-none transition-colors"
    >
      <Icon size={20} />
      <span>{keyName}</span>
    </button>
  );
}

function ActionPicker<T>({
  items,
  label,
  icon: Icon,
  identify,
  describe,
  run,
}: {
  items: T[];
  label: string;
  icon: LucideIcon;
  identify: (item: T) => string;
  describe: (item: T) => string;
  run: (item: T) => void;
}) {
  const t = useT();
  const [choice, setChoice] = useState('');
  const selected = items.find((item) => identify(item) === choice);
  const action = t('执行{label}', 'Run {label}', { label: selected ? describe(selected) : label });
  return (
    <div className="picker flex min-w-0 gap-2">
      <label className="relative flex min-w-0 flex-1 items-center rounded-lg border border-line bg-well text-ink-2 focus-within:border-pond">
        <Icon size={15} className="pointer-events-none absolute left-3" />
        <select
          className="h-full w-full min-w-0 cursor-pointer appearance-none truncate pl-9 pr-7 text-[13px] outline-none disabled:cursor-default disabled:opacity-60"
          aria-label={label}
          value={selected ? choice : ''}
          disabled={!items.length}
          onChange={(event) => setChoice(event.target.value)}
        >
          <option value="" disabled>
            {items.length ? label : t('暂无{label}', 'No {label}', { label })}
          </option>
          {items.map((item) => (
            <option key={identify(item)} value={identify(item)}>
              {describe(item)}
            </option>
          ))}
        </select>
        <ChevronDown size={14} className="pointer-events-none absolute right-2 text-ink-3" />
      </label>
      <Button
        variant="ghost"
        size="icon"
        className="aspect-square h-full w-auto shrink-0"
        title={action}
        aria-label={action}
        disabled={!selected}
        onClick={() => selected && run(selected)}
      >
        <Play size={14} />
      </Button>
    </div>
  );
}

export function Hands({ observation, skills, sounds, held, press, release, onSkill, onSound, onWake }: Props) {
  const t = useT();
  const driving = observation?.driving;
  const limited = driving?.limited_by ?? [];

  return (
    <div className="controls flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-0 flex-1 items-center gap-4 px-4 pb-3">
        <div className="pad grid shrink-0 grid-cols-3 gap-2" role="group" aria-label={t('驾驶', 'Driving')}>
          <PadKey dir="ccw" keyName="Q" caption={t('左转', 'left')} held={held} press={press} release={release} />
          <PadKey dir="fwd" keyName="W" caption={t('前进', 'ahead')} held={held} press={press} release={release} />
          <PadKey dir="cw" keyName="E" caption={t('右转', 'right')} held={held} press={press} release={release} />
          <PadKey
            dir="left"
            keyName="A"
            caption={t('左移', 'strafe L')}
            held={held}
            press={press}
            release={release}
          />
          <PadKey dir="back" keyName="S" caption={t('后退', 'back')} held={held} press={press} release={release} />
          <PadKey
            dir="right"
            keyName="D"
            caption={t('右移', 'strafe R')}
            held={held}
            press={press}
            release={release}
          />
        </div>

        <div className="actions flex min-w-0 flex-1 flex-col">
          <Button
            variant="ghost"
            className="w-full shrink-0 border-pond/20 bg-pond/10 text-pond hover:bg-pond/20"
            onClick={onWake}
            title={t('上电并回到初始姿态', 'Power up and return home')}
          >
            <Power size={14} />
            {t('起立', 'Stand up')}
          </Button>
          <ActionPicker
            items={skills}
            label={t('技能', 'Skills')}
            icon={Layers}
            identify={(skill) => skill}
            describe={(skill) => skill}
            run={onSkill}
          />
          <ActionPicker
            items={sounds}
            label={t('声音', 'Sounds')}
            icon={Music2}
            identify={(sound) => JSON.stringify([sound.name, sound.args, sound.label])}
            describe={(sound) => sound.label || sound.name}
            run={onSound}
          />
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-line-soft px-4 py-2 text-xs text-ink-3">
        <span>
          {t('控制来源', 'Input')}{' '}
          <span className={driving?.source ? 'text-ink-2' : ''}>{driving?.source ?? t('无', 'None')}</span>
        </span>
        {held.length > 0 && (
          <span className="inline-flex items-center gap-1 text-pond">
            <span className="size-1 rounded-full bg-pond" />
            {t('手动控制', 'Manual')}
          </span>
        )}
        {driving?.pad && <span className="text-bill">{t('手柄接管中', 'gamepad has it')}</span>}
        {limited.length > 0 && (
          <span>
            {t('限速', 'limit')} <span className="text-ink-2">{limited.join(' ')}</span>
          </span>
        )}
        <span className="ml-auto">8 Hz</span>
      </div>
    </div>
  );
}
