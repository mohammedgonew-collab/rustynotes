import { useEffect, useRef } from 'react';
import { Icon, KIND_ICON } from './Icon';
import type { NoteKind } from '../bridge';
import type { UiStrings } from '../i18n/translations';

const KIND_ORDER: NoteKind[] = ['note', 'highlight', 'question'];

export interface NoteEditorProps {
  strings: UiStrings;
  mode: 'create' | 'edit';
  anchorText: string;
  kind: NoteKind;
  body: string;
  tag: string;
  tagSuggestions: string[];
  error: string | null;
  busy: boolean;
  onKindChange: (kind: NoteKind) => void;
  onBodyChange: (value: string) => void;
  onTagChange: (value: string) => void;
  onSave: () => void;
  onCancel: () => void;
}

export function NoteEditor({
  strings,
  mode,
  anchorText,
  kind,
  body,
  tag,
  tagSuggestions,
  error,
  busy,
  onKindChange,
  onBodyChange,
  onTagChange,
  onSave,
  onCancel,
}: NoteEditorProps) {
  const bodyRef = useRef<HTMLTextAreaElement | null>(null);

  // Focus the body when the editor opens, and again when it switches target.
  useEffect(() => {
    bodyRef.current?.focus();
    bodyRef.current?.setSelectionRange(body.length, body.length);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, anchorText]);

  return (
    <form
      className="editor"
      onSubmit={(event) => {
        event.preventDefault();
        onSave();
      }}
    >
      <div className="editor__head">
        <span className="editor__label">
          {mode === 'edit' ? strings.editNoteLabel : strings.addNote}
        </span>
        <span className="editor__anchor" title={anchorText}>
          <span className="editor__anchor-text" dir="auto">
            {anchorText}
          </span>
        </span>
        <button
          type="button"
          className="btn btn--ghost btn--sm btn--icon editor__close"
          onClick={onCancel}
          aria-label={strings.closeEditor}
          title={strings.cancel}
        >
          <Icon name="close" />
        </button>
      </div>

      <div
        className="kind-pills"
        role="group"
        aria-label={strings.kindGroupAria}
      >
        {KIND_ORDER.map((value) => (
          <button
            key={value}
            type="button"
            className="kind-pill"
            data-kind={value}
            aria-pressed={kind === value}
            disabled={mode === 'edit'}
            title={mode === 'edit' ? strings.kindLockedHint : strings.kinds[value]}
            onClick={() => onKindChange(value)}
          >
            <Icon name={KIND_ICON[value]} />
            <span>{strings.kinds[value]}</span>
          </button>
        ))}
      </div>

      <textarea
        ref={bodyRef}
        className="field"
        dir="auto"
        rows={4}
        value={body}
        placeholder={strings.bodyPlaceholder}
        onChange={(event) => onBodyChange(event.target.value)}
        aria-label={strings.bodyPlaceholder}
      />

      <div className="field-row">
        <Icon name="tag" className="field-row__icon" />
        <input
          className="field field--sm"
          type="text"
          dir="auto"
          value={tag}
          placeholder={strings.tagPlaceholder}
          onChange={(event) => onTagChange(event.target.value)}
          aria-label={strings.tagLabel}
          list="rn-tag-suggestions"
        />
        <datalist id="rn-tag-suggestions">
          {tagSuggestions.map((suggestion) => (
            <option key={suggestion} value={suggestion} />
          ))}
        </datalist>
      </div>

      {error && (
        <p className="editor__error" role="alert">
          {error}
        </p>
      )}

      <div className="editor__foot">
        <button
          type="button"
          className="btn btn--ghost btn--sm"
          onClick={onCancel}
        >
          {strings.cancel}
        </button>
        <span className="spacer" />
        <button type="submit" className="btn btn--primary btn--sm" disabled={busy}>
          {strings.save}
        </button>
      </div>
    </form>
  );
}