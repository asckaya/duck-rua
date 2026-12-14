import { useEffect, useState } from 'react';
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
        variant === 'primary' && 'border-ink bg-ink font-medium text-void hover:bg-ink/85',
        variant === 'accent' && 'border-transparent bg-pond text-void font-semibold hover:brightness-95',
        variant === 'danger' &&
          'border-transparent bg-[#c93842] font-semibold tracking-[0.08em] text-white hover:brightness-110',
        variant === 'ghost' && 'border-line bg-raise text-ink-2 hover:border-ink-3 hover:text-ink',
        variant === 'quiet' && 'border-transparent bg-transparent text-ink-2 hover:bg-raise hover:text-ink',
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
        'grid size-8 shrink-0 place-items-center rounded-md border border-transparent text-ink-3',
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
export function Field(props: FieldProps & ({ children: ReactNode } | (InputProps & { children?: undefined }))) {
  const { label, hint, aside, className, ...input } = props;
  return (
    <label className={cn('block', className)}>
      <span className="mb-1 flex items-baseline gap-2 text-xs text-ink-2">
        {label}
        {aside ? <span className="ml-auto normal-case tracking-normal">{aside}</span> : null}
      </span>
      {'children' in props && props.children !== undefined ? props.children : <Input {...(input as InputProps)} />}
      {hint ? <span className="mt-1 block text-xs leading-snug text-ink-3">{hint}</span> : null}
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
        'h-10 w-full rounded-lg border border-line bg-well/70 px-2.5 font-mono text-[13px] text-ink',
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
    <kbd
      className={cn(
        'rounded-[4px] border border-current/25 px-1 font-mono text-[9.5px] leading-4 opacity-60',
        className,
      )}
    >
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
