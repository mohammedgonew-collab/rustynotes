import { useEffect, useRef } from 'react';
import { Icon } from './Icon';
import type { IconName } from './Icon';
import { buildSettings } from '../settings/schema';
import type { SettingField } from '../settings/schema';
import type { UiStrings } from '../i18n/translations';
import type { SettingsContext } from '../settings/schema';

export type SettingsScreenProps = SettingsContext;

/**
 * Settings as a screen of its own: sections down the page instead of a modal
 * sheet, so it can grow. The sections and their controls come from
 * src/settings/schema.ts; this file only knows how to paint each kind of
 * field, which is why a new setting is a line of data and not a new block of
 * markup.
 */
export function SettingsScreen(props: SettingsScreenProps) {
  const backRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    backRef.current?.focus();
  }, []);

  const strings: UiStrings = props.strings;
  const sections = buildSettings(props);

  return (
    <div className="settings" role="region" aria-label={strings.settingsTitle}>
      <header className="settings__head">
        <button
          ref={backRef}
          type="button"
          className="btn btn--ghost btn--sm btn--icon"
          onClick={props.onBack}
          aria-label={strings.settingsBack}
          title={strings.settingsBack}
        >
          <Icon name="chevron" className="icon--flip" />
        </button>
        <div className="settings__heading">
          <h1 className="settings__title">{strings.settingsTitle}</h1>
          <p className="settings__subtitle">{strings.settingsSubtitle}</p>
        </div>
      </header>

      <div className="settings__body">
        {sections.map((section) => (
          <section
            key={section.id}
            className="settings__section"
            aria-labelledby={`set-${section.id}`}
          >
            <h2 className="settings__section-title" id={`set-${section.id}`}>
              {section.title}
            </h2>
            {section.fields.map((field) => (
              <Field key={field.id} field={field} />
            ))}
          </section>
        ))}
      </div>
    </div>
  );
}

/** The label-and-hint pair every row starts with. */
function Label({ label, hint }: { label: string; hint?: string }) {
  return (
    <div className="settings__label">
      <span>{label}</span>
      {hint ? <span className="settings__hint">{hint}</span> : null}
    </div>
  );
}

function Field({ field }: { field: SettingField }) {
  switch (field.kind) {
    case 'theme':
      return (
        <div className="settings__row settings__row--stack">
          <Label label={field.label} hint={field.hint} />
          <div className="theme-grid">
            {field.options.map((option) => (
              <button
                key={option.id}
                type="button"
                className="theme-option"
                data-preset={option.id}
                aria-pressed={field.value === option.id}
                title={option.blurb}
                onClick={() => field.onChange(option.id)}
              >
                <span
                  className="theme-option__preview"
                  style={{
                    background: `linear-gradient(135deg, ${option.ground}, ${option.surface})`,
                  }}
                >
                  {option.dots.map((dot, index) => (
                    <span
                      key={index}
                      className="theme-option__dot"
                      style={{ background: dot }}
                    />
                  ))}
                </span>
                <span className="theme-option__name">{option.label}</span>
              </button>
            ))}
          </div>
        </div>
      );

    case 'segmented':
      return (
        <div className="settings__row">
          <Label label={field.label} hint={field.hint} />
          <div className="seg" role="group" aria-label={field.label}>
            {field.options.map((option) => (
              <button
                key={option.value}
                type="button"
                className="seg__btn"
                aria-pressed={field.value === option.value}
                onClick={() => field.onChange(option.value)}
              >
                {option.label}
              </button>
            ))}
          </div>
        </div>
      );

    case 'toggle':
      return (
        <div className="settings__row">
          <Label label={field.label} hint={field.hint} />
          <button
            type="button"
            className="switch"
            role="switch"
            aria-checked={field.value}
            aria-label={field.label}
            data-on={field.value ? 'true' : 'false'}
            onClick={() => field.onChange(!field.value)}
          >
            <span className="switch__knob" />
          </button>
        </div>
      );

    case 'choices':
      return (
        <div className="settings__row settings__row--stack">
          <div className="settings__label">
            <span>{field.label}</span>
          </div>
          <div className="load-choices" role="group" aria-label={field.label}>
            {field.options.map((option) => (
              <button
                key={option.value}
                type="button"
                className="load-choice"
                data-mode={option.value}
                aria-pressed={field.value === option.value}
                onClick={() => field.onChange(option.value)}
              >
                <span className="load-choice__name">{option.label}</span>
                <span className="load-choice__hint">{option.hint}</span>
              </button>
            ))}
          </div>
          {field.note ? <p className="settings__hint">{field.note}</p> : null}
        </div>
      );

    case 'dots':
      return (
        <div className="settings__row">
          <Label label={field.label} hint={field.hint} />
          <div className="dot-row" aria-hidden="true">
            {field.dots.map((dot) => (
              <span key={dot} className={`dot ${dot}`} />
            ))}
          </div>
        </div>
      );

    case 'path':
      return (
        <div className="settings__row settings__row--stack">
          <p className="settings__path" dir="ltr">
            {field.value}
          </p>
        </div>
      );

    case 'text':
      if (field.tone === 'prose') {
        return <p className="settings__prose">{field.text}</p>;
      }
      if (field.tone === 'warn') {
        return (
          <div className="settings__row settings__row--stack">
            <p className="settings__warn">{field.text}</p>
          </div>
        );
      }
      return (
        <div className="settings__row settings__row--stack">
          <p className="settings__hint">{field.text}</p>
        </div>
      );

    case 'readout':
      return (
        <div className="settings__row settings__row--tight">
          {field.label ? <span className="settings__label">{field.label}</span> : null}
          <span className={`settings__hint${field.mono ? ' tnum' : ''}`}>{field.value}</span>
        </div>
      );

    case 'actions':
      return (
        <div className="settings__row settings__row--stack">
          <div className="settings__actions">
            {field.actions.map((action) => (
              <button
                key={action.id}
                type="button"
                className="btn btn--sm"
                onClick={action.run}
                disabled={action.disabled}
              >
                {action.icon ? (
                  <Icon
                    name={action.icon as IconName}
                    className={action.busy ? 'spin' : undefined}
                  />
                ) : null}
                <span>{action.label}</span>
              </button>
            ))}
          </div>
        </div>
      );

    case 'removed':
      return (
        <div className="settings__row settings__row--stack">
          <Label label={field.label} hint={field.hint} />
          {field.rows.length === 0 ? (
            <p className="settings__empty">{field.empty}</p>
          ) : (
            <ul className="removed-list">
              {field.rows.map((row) => (
                <li key={row.path} className="removed-row" data-missing={row.gone}>
                  <span className="removed-row__body">
                    <span className="removed-row__name" dir="auto">
                      {row.name}
                    </span>
                    <span className="removed-row__where">{row.where}</span>
                  </span>
                  {!row.gone && (
                    <button
                      type="button"
                      className="btn btn--sm"
                      onClick={() => field.onRestore(row.path)}
                    >
                      {field.restoreLabel}
                    </button>
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
      );

    case 'input':
      return (
        <div className="settings__row settings__row--stack">
          <Label label={field.label} hint={field.hint} />
          <input
            className="field settings__input"
            type={field.secret ? 'password' : 'text'}
            dir={field.dir}
            spellCheck={false}
            autoComplete="off"
            autoCapitalize="off"
            value={field.value}
            placeholder={field.placeholder}
            aria-label={field.label}
            disabled={field.busy}
            onChange={(event) => field.onChange(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && field.onSubmit) field.onSubmit();
            }}
          />
        </div>
      );

    case 'advanced':
      /* A folded group: one line to open it, and nothing inside is on screen
         until it is opened. Closed by default, because the ordinary state is
         that the key is already in the build. */
      return (
        <details className="settings__advanced">
          <summary className="settings__advanced-summary">
            <Icon name="chevron" className="settings__advanced-mark" />
            <span>{field.label}</span>
            {field.hint ? <span className="settings__hint">{field.hint}</span> : null}
          </summary>
          <div className="settings__advanced-body">
            {field.fields.map((inner) => (
              <Field key={inner.id} field={inner} />
            ))}
          </div>
        </details>
      );

    case 'keys':
      return (
        <div className="kbd-list">
          {field.rows.map((entry) => (
            <div className="kbd-list__row" key={entry.label}>
              <span className="kbd-list__keys" dir="ltr">
                {entry.keys.map((key) => (
                  <span className="kbd" key={key}>
                    {key}
                  </span>
                ))}
              </span>
              <span>{entry.label}</span>
            </div>
          ))}
        </div>
      );

    default:
      return null;
  }
}
