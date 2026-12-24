import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';
import type { CommandSpec } from '../registry/commands';

export interface StatusBarProps {
  strings: UiStrings;
  hasDocument: boolean;
  busy: boolean;
  hashWarning: boolean;
  flash: { text: string; tone: 'ok' | 'error' } | null;
  hint: string;
  /** The document actions, declared in src/registry/commands.ts. */
  commands: CommandSpec[];
}

/**
 * The footer. The bar above carries the document's name, its counts, the page
 * and the zoom, so this strip keeps what has no other home: the mode hint, any
 * warning about the file, the last result, and the export that writes the
 * notes into the PDF.
 *
 * The action buttons are painted from `commands`, so this file holds no list
 * of its own and a new action is a line in the registry.
 */
export function StatusBar({
  strings,
  hasDocument,
  busy,
  hashWarning,
  flash,
  hint,
  commands,
}: StatusBarProps) {
  return (
    <footer className="statusbar">
      <div className="statusbar__group">
        {hashWarning && (
          <span
            className="statusbar__warn"
            title={strings.hashWarning}
            aria-label={strings.hashWarning}
          >
            <Icon name="info" />
          </span>
        )}
        <span className="statusbar__hint truncate">{hint}</span>
      </div>

      <div className="statusbar__group statusbar__group--end">
        {flash ? (
          <span
            className="statusbar__flash"
            data-tone={flash.tone}
            role="status"
            aria-live="polite"
          >
            <Icon name={flash.tone === 'ok' ? 'check' : 'info'} />
            {flash.text}
          </span>
        ) : (
          hasDocument && (
            <>
              {commands.map((command) => (
                <button
                  key={command.id}
                  type="button"
                  className={`btn btn--sm${command.tone === 'primary' ? ' btn--primary' : ''}${
                    command.id === 'ocr' ? ' statusbar__ocr' : ''
                  }`}
                  onClick={command.run}
                  disabled={command.disabled ?? busy}
                  aria-pressed={command.active === undefined ? undefined : command.active}
                  aria-label={command.ariaLabel}
                  title={command.title}
                >
                  <Icon name={command.icon} />
                  <span>{command.label}</span>
                  {command.badge ? (
                    <span className="statusbar__dot" aria-hidden="true" />
                  ) : null}
                </button>
              ))}
            </>
          )
        )}
      </div>
    </footer>
  );
}