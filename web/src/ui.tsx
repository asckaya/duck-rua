import { useCallback, useEffect, useState } from 'react';
import type { ButtonHTMLAttributes, ChangeEvent, InputHTMLAttributes, ReactNode, Ref } from 'react';
import { clsx } from 'clsx';
import type { ClassValue } from 'clsx';
import { twMerge } from 'tailwind-merge';

export const cn = (...parts: ClassValue[]) => twMerge(clsx(parts));

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: 'primary' | 'accent' | 'ghost' | 'danger' | 'quiet';
  size?: 'xs' | 'sm' | 'md' | 'icon';
  /** A control that is currently doing its job (a held key, a listening mic, a pressed toggle). */
  live?: boolean;
};

/**
 * One button, four weights. `primary` is the only one that is filled with ink — in a console
 * where every other surface is graphite, the filled control is the one that commits.
 */
export function Button({ variant = 'ghost', size = 'sm', live, className, ...rest }: ButtonProps) {
  return (
    <button
      type="button"
      className={cn(
        'inline-flex select-none items-center justify-center gap-1.5 rounded-lg border font-ui',
        'transition-[background-color,border-color,color,transform] duration-120 ease-out',
        'disabled:pointer-events-none disabled:opacity-40 active:translate-y-px',
        size === 'xs' && 'h-6 px-2 text-[11px]',
        size === 'sm' && 'h-8 px-3 text-[12px]',
        size === 'md' && 'h-10 px-4 text-[13px]',
        size === 'icon' && 'size-8 p-0',
        variant === 'primary' && 'border-ink bg-ink font-medium text-void hover:bg-white',
        variant === 'accent' && 'border-pond/40 bg-pond/20 text-pond hover:bg-pond/30',
        variant === 'danger' &&
          'border-transparent bg-rust font-semibold tracking-[0.08em] text-white hover:brightness-110',
        variant === 'ghost' &&
          'border-line bg-raise text-ink-2 hover:border-ink-3 hover:text-ink',
        variant === 'quiet' &&
          'border-transparent bg-transparent text-ink-2 hover:bg-raise hover:text-ink',
        live && 'border-pond/60 bg-pond/15 text-pond',
        className,
      )}
      {...rest}
    />
  );
}

/** A square icon button: the tooltip and the accessible name are the same words. */
export function IconButton({
  label,
  active,
  className,
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string; active?: boolean }) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={active}
      className={cn(
        'grid size-7 shrink-0 place-items-center rounded-md border border-transparent text-ink-3',
        'transition-colors duration-120 hover:bg-raise hover:text-ink',
        'disabled:pointer-events-none disabled:opacity-30',
        active && 'bg-pond/15 text-pond',
        className,
      )}
      {...rest}
    >
      {children}
    </button>
  );
}

/** A skill, a sound, a preset — things you press once and do not hold. */
export function Chip({
  className,
  active,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { active?: boolean }) {
  return (
    <button
      type="button"
      className={cn(
        'rounded-md border px-2 py-[3px] font-mono text-[11px] leading-5 text-ink-2',
        'border-line bg-raise/60 transition-colors duration-120',
        'hover:border-ink-3 hover:text-ink disabled:opacity-40',
        active && 'border-pond/60 bg-pond/15 text-pond',
        className,
      )}
      {...rest}
    />
  );
}

/** A labelled instrument. The stamp is the duck's own word for it, not an icon. */
export function Panel({
  stamp,
  name,
  meta,
  aside,
  actions,
  children,
  className,
  bodyClassName,
}: {
  stamp: string;
  name: string;
  meta?: ReactNode;
  aside?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
  bodyClassName?: string;
}) {
  return (
    <section className={cn('panel flex min-h-0 flex-col rounded-panel', className)}>
      <header className="flex shrink-0 items-center gap-2 border-b border-line-soft px-3 py-2">
        <span
          aria-hidden="true"
          className="grid size-5 place-items-center rounded-[5px] border border-line bg-raise font-ming text-[11px] leading-none text-ink-2"
        >
          {stamp}
        </span>
        <h2 className="text-[12px] font-medium tracking-[0.02em] text-ink">{name}</h2>
        {meta ? (
          <span className="truncate font-mono text-[10.5px] tracking-[0.04em] text-ink-3">
            {meta}
          </span>
        ) : null}
        {aside ? <span className="ml-auto">{aside}</span> : null}
        {actions ? <div className={cn('flex items-center gap-1', !aside && 'ml-auto')}>{actions}</div> : null}
      </header>
      <div className={cn('min-h-0 flex-1', bodyClassName)}>{children}</div>
    </section>
  );
}

/** A titled group inside the settings drawer. */
export function Group({ stamp, title, note, children }: { stamp: string; title: string; note?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line-soft px-4 py-4 last:border-b-0">
      <h3 className="mb-1 flex items-center gap-2 text-[12px] font-medium tracking-[0.02em] text-ink">
        <span
          aria-hidden="true"
          className="grid size-5 place-items-center rounded-[5px] border border-line bg-raise font-ming text-[11px] leading-none text-ink-2"
        >
          {stamp}
        </span>
        {title}
      </h3>
      {note ? <p className="mb-3 text-[11.5px] leading-relaxed text-ink-3">{note}</p> : null}
      <div className="space-y-2.5">{children}</div>
    </section>
  );
}

type FieldProps = {
  label: string;
  hint?: ReactNode;
  /** A token or a range printed at the far end of the label line. */
  aside?: ReactNode;
  className?: string;
};

/**
 * A labelled input, or a labelled slot for anything else. The bare-input form exists so a row of
 * fifteen settings does not have to repeat the same three className strings.
 */
export function Field(
  props: FieldProps & ({ children: ReactNode } | (InputProps & { children?: undefined })),
) {
  const { label, hint, aside, className } = props;
  return (
    <label className={cn('block', className)}>
      <span className="mb-1 flex items-baseline gap-2 text-[10px] uppercase tracking-[0.12em] text-ink-3">
        {label}
        {aside ? <span className="ml-auto normal-case tracking-normal">{aside}</span> : null}
      </span>
      {'children' in props && props.children !== undefined ? props.children : <Input {...(props as InputProps)} />}
      {hint ? <span className="mt-1 block text-[10.5px] leading-snug text-ink-3">{hint}</span> : null}
    </label>
  );
}

type InputProps = Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange'> & {
  value: string;
  onChange: (event: ChangeEvent<HTMLInputElement>) => void;
  inputRef?: Ref<HTMLInputElement>;
};

/** The one text input. Focus is marked with the interactive colour, never with a glow. */
export function Input({ className, inputRef, ...rest }: InputProps) {
  return (
    <input
      ref={inputRef}
      className={cn(
        'h-8 w-full rounded-lg border border-line bg-well/70 px-2.5 font-mono text-[11.5px] text-ink',
        'outline-none transition-colors duration-120 placeholder:text-ink-3/60',
        'hover:border-line/80 focus:border-pond/60 focus:bg-well',
        className,
      )}
      {...rest}
    />
  );
}

/** A number that must not wiggle as it changes. */
export function Num({ children, className }: { children: ReactNode; className?: string }) {
  return <span className={cn('font-mono tabular-nums', className)}>{children}</span>;
}

export function Kbd({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <kbd className={cn('rounded-[4px] border border-current/25 px-1 font-mono text-[9.5px] leading-4 opacity-60', className)}>
      {children}
    </kbd>
  );
}

/** A signal dot: the only place colour appears on its own. */
export function Dot({ tone, pulse }: { tone: 'ok' | 'bad' | 'warn' | 'idle'; pulse?: boolean }) {
  return (
    <span
      aria-hidden="true"
      className={cn(
        'size-[6px] shrink-0 rounded-full',
        pulse && 'animate-pulse',
        tone === 'ok' && 'bg-reed shadow-[0_0_6px] shadow-reed/50',
        tone === 'bad' && 'bg-rust shadow-[0_0_6px] shadow-rust/50',
        tone === 'warn' && 'bg-bill shadow-[0_0_6px] shadow-bill/50',
        tone === 'idle' && 'bg-ink-3/60',
      )}
    />
  );
}

/** True while the viewport is at most `width` px. Layout-only; no data depends on it. */
export function useMedia(query: string) {
  const read = () => (typeof window === 'undefined' ? false : window.matchMedia(query).matches);
  const [match, setMatch] = useState(read);
  useEffect(() => {
    const list = window.matchMedia(query);
    const update = () => setMatch(list.matches);
    update();
    list.addEventListener('change', update);
    return () => list.removeEventListener('change', update);
  }, [query]);
  return match;
}

/** Scroll the page to the top of a section on a phone, where every pane is out of sight. */
export function useAnchored(enabled: boolean) {
  return useCallback(
    (id: string) => {
      if (!enabled) return;
      document.getElementById(id)?.scrollIntoView({ block: 'start', behavior: 'smooth' });
    },
    [enabled],
  );
}
