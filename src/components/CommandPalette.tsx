import { useEffect, useMemo, useRef, useState } from 'react';
import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';

/** One thing the app can already do, offered by name. */
export interface Command {
  id: string;
  label: string;
  /** The keys that do the same thing, when there are any. */
  hint?: string;
  run: () => void;
}

export interface CommandPaletteProps {
  open: boolean;
  strings: UiStrings;
  commands: Command[];
  onClose: () => void;
}

/**
 * Every action the app already has, in one list you can type at.
 *
 * The palette adds no action of its own: each row calls the same function the
 * button or the key calls, so there is one behaviour to keep right, not two.
 */
export function CommandPalette({ open, strings, commands, onClose }: CommandPaletteProps) {
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) return;
    setQuery('');
    setActive(0);
    const timer = window.setTimeout(() => inputRef.current?.focus(), 0);
    return () => window.clearTimeout(timer);
  }, [open]);

  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return commands;
    return commands.filter((command) => command.label.toLowerCase().includes(needle));
  }, [commands, query]);

  useEffect(() => {
    setActive(0);
  }, [query]);

  if (!open) return null;

  const runAt = (index: number) => {
    const command = shown[index];
    if (!command) return;
    onClose();
    command.run();
  };

  return (
    <div
      className="scrim scrim--modal cmd__scrim"
      role="dialog"
      aria-modal="true"
      aria-label={strings.paletteTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="cmd">
        <div className="cmd__field">
          <Icon name="search" />
          <input
            ref={inputRef}
            type="text"
            className="cmd__input"
            value={query}
            placeholder={strings.palettePlaceholder}
            aria-label={strings.palettePlaceholder}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'ArrowDown') {
                event.preventDefault();
                setActive((current) => Math.min(shown.length - 1, current + 1));
              } else if (event.key === 'ArrowUp') {
                event.preventDefault();
                setActive((current) => Math.max(0, current - 1));
              } else if (event.key === 'Enter') {
                event.preventDefault();
                runAt(active);
              } else if (event.key === 'Escape') {
                event.preventDefault();
                onClose();
              }
            }}
          />
        </div>
        {shown.length === 0 ? (
          <p className="cmd__empty">{strings.paletteEmpty}</p>
        ) : (
          <ul className="cmd__list" role="listbox" aria-label={strings.paletteTitle}>
            {shown.map((command, index) => (
              <li key={command.id}>
                <button
                  type="button"
                  role="option"
                  aria-selected={index === active}
                  className="cmd__row"
                  data-active={index === active ? 'true' : 'false'}
                  onMouseEnter={() => setActive(index)}
                  onClick={() => runAt(index)}
                >
                  <span className="cmd__label">{command.label}</span>
                  {command.hint && (
                    <bdi className="cmd__hint" dir="ltr">
                      {command.hint}
                    </bdi>
                  )}
                </button>
              </li>
            ))}
          </ul>
        )}
        <p className="cmd__foot">{strings.paletteHint}</p>
      </div>
    </div>
  );
}
