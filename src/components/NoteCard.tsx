import { useState } from 'react';
import { Icon, KIND_ICON } from './Icon';
import type { Note } from '../bridge';
import type { UiStrings } from '../i18n/translations';

export interface NoteCardProps {
  strings: UiStrings;
  lang: 'en' | 'ar';
  note: Note;
  selected: boolean;
  onSelect: () => void;
  onEdit: () => void;
  onDelete: () => void;
  /** Points at this card's word on the page while the card is under the hand. */
  onHover: (id: number | null) => void;
}

function timeLabel(seconds: number, lang: 'en' | 'ar'): string {
  const locale = lang === 'ar' ? 'ar-EG-u-nu-latn' : 'en-GB';
  try {
    return new Date(seconds * 1000).toLocaleTimeString(locale, {
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return '';
  }
}

/**
 * One note on the page: a kind bar down the leading edge, a kind badge, the
 * anchored word, the body in the language it was written in, its tag, and the
 * time. Hovering or focusing reveals edit and delete.
 */
export function NoteCard({
  strings,
  lang,
  note,
  selected,
  onSelect,
  onEdit,
  onDelete,
  onHover,
}: NoteCardProps) {
  const [confirming, setConfirming] = useState(false);

  return (
    <li
      className="note-card"
      data-kind={note.kind}
      data-selected={selected}
      onClick={onSelect}
      onMouseEnter={() => onHover(note.id)}
      onMouseLeave={() => onHover(null)}
      onFocus={() => onHover(note.id)}
      onBlur={() => onHover(null)}
    >
      <div className="note-card__top">
        <span className="kind-badge">
          <Icon name={KIND_ICON[note.kind]} />
          {strings.kinds[note.kind]}
        </span>

        <span className="note-card__anchor" title={note.anchor.word_text} dir="auto">
          {note.anchor.word_text}
        </span>

        <div className="note-card__actions">
          <button
            type="button"
            className="btn btn--ghost btn--sm btn--icon"
            onClick={(event) => {
              event.stopPropagation();
              onEdit();
            }}
            aria-label={strings.editNoteAria(note.anchor.word_text)}
            title={strings.edit}
          >
            <Icon name="pencil" />
          </button>
          <button
            type="button"
            className="btn btn--ghost btn--sm btn--icon"
            onClick={(event) => {
              event.stopPropagation();
              setConfirming(true);
            }}
            aria-label={strings.deleteNoteAria(note.anchor.word_text)}
            title={strings.delete}
          >
            <Icon name="trash" />
          </button>
        </div>
      </div>

      <p className="note-card__body" dir="auto">
        {note.body}
      </p>

      <div className="note-card__foot">
        {note.tag && (
          <span className="tag-chip">
            <Icon name="tag" />
            <span className="tag-chip__text" dir="auto">
              {note.tag}
            </span>
          </span>
        )}
        <span className="note-card__time tnum" dir="ltr">
          {timeLabel(note.updated_at, lang)}
        </span>
      </div>

      {confirming && (
        <div className="confirm-strip" onClick={(event) => event.stopPropagation()}>
          <span className="confirm-strip__text">
            {strings.confirmRemoveBody}
          </span>
          <button
            type="button"
            className="btn btn--sm btn--danger"
            onClick={() => {
              setConfirming(false);
              onDelete();
            }}
          >
            {strings.confirmRemove}
          </button>
          <button
            type="button"
            className="btn btn--ghost btn--sm"
            onClick={() => setConfirming(false)}
          >
            {strings.confirmNo}
          </button>
        </div>
      )}
    </li>
  );
}
