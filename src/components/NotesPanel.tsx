import { Icon } from './Icon';
import { NoteCard } from './NoteCard';
import { NoteEditor } from './NoteEditor';
import type { Note, NoteKind } from '../bridge';
import type { UiStrings } from '../i18n/translations';

export interface EditorModel {
  mode: 'create' | 'edit';
  /** Set when editing an existing note. */
  noteId: number | null;
  anchorText: string;
  kind: NoteKind;
  body: string;
  tag: string;
  error: string | null;
}

export interface NotesPanelProps {
  strings: UiStrings;
  lang: 'en' | 'ar';
  page: number;
  notes: Note[];
  selectedNoteId: number | null;
  hasTextLayer: boolean;
  editor: EditorModel | null;
  tagSuggestions: string[];
  busy: boolean;
  onSelectNote: (note: Note) => void;
  onStartEdit: (note: Note) => void;
  onDeleteNote: (note: Note) => void;
  /** Opens the whole-document list: every note and mark, not just this page. */
  onOpenStudy: () => void;
  onKindChange: (kind: NoteKind) => void;
  onBodyChange: (value: string) => void;
  onTagChange: (value: string) => void;
  onSave: () => void;
  onCancelEditor: () => void;
  onClose: () => void;
  /** Arms word-pick mode on the page. */
  onPickWord: () => void;
  picking: boolean;
  /** In study mode the header carries the beside/over switch. */
  studyMode?: boolean;
  studyNotes?: 'side' | 'over';
  onStudyNotes?: (where: 'side' | 'over') => void;
  onHover?: (id: number | null) => void;
}

export function NotesPanel({
  strings,
  lang,
  page,
  notes,
  selectedNoteId,
  hasTextLayer,
  editor,
  tagSuggestions,
  busy,
  onSelectNote,
  onStartEdit,
  onDeleteNote,
  onOpenStudy,
  onKindChange,
  onBodyChange,
  onTagChange,
  onSave,
  onCancelEditor,
  onClose,
  onPickWord,
  picking,
  studyMode = false,
  studyNotes = 'side',
  onStudyNotes,
  onHover = () => {},
}: NotesPanelProps) {
  return (
    <aside className="panel" aria-label={strings.notesPanelTitle}>
      <div className="panel__head">
        <div className="panel__titles">
          <h2 className="panel__title">{strings.notesPanelTitle}</h2>
          <span className="panel__subtitle">
            {strings.notesPanelSubtitle(page)}
          </span>
        </div>
        <span className="panel__count tnum">{notes.length}</span>
        <button
          type="button"
          className="btn btn--ghost btn--sm btn--icon"
          onClick={onOpenStudy}
          aria-label={strings.studyAction}
          title={strings.studyAction}
          data-testid="study-open"
        >
          <Icon name="book" />
        </button>
        {studyMode && onStudyNotes ? (
          <div className="seg" role="group" aria-label={strings.studyNotesLabel}>
            {(['side', 'over'] as const).map((where) => (
              <button
                key={where}
                type="button"
                className="seg__btn"
                aria-pressed={studyNotes === where}
                onClick={() => onStudyNotes(where)}
              >
                {where === 'side' ? strings.studyNotesSide : strings.studyNotesOver}
              </button>
            ))}
          </div>
        ) : (
          <button
            type="button"
            className="btn btn--ghost btn--sm btn--icon"
            onClick={onClose}
            aria-label={strings.closePanel}
            title={strings.closePanel}
          >
            <Icon name="panel" className="icon--mirror" />
          </button>
        )}
      </div>

      <div className="panel__body">
        {!hasTextLayer && (
          <div className="empty-card">
            <span className="empty-card__glyph">
              <Icon name="info" />
            </span>
            <p className="empty-card__body">{strings.noTextLayerNotice}</p>
          </div>
        )}

        {editor && (
          <NoteEditor
            strings={strings}
            mode={editor.mode}
            anchorText={editor.anchorText}
            kind={editor.kind}
            body={editor.body}
            tag={editor.tag}
            tagSuggestions={tagSuggestions}
            error={editor.error}
            busy={busy}
            onKindChange={onKindChange}
            onBodyChange={onBodyChange}
            onTagChange={onTagChange}
            onSave={onSave}
            onCancel={onCancelEditor}
          />
        )}

        {notes.length > 0 && (
          <div className="panel__label">
            {strings.notesCount(notes.length)}
          </div>
        )}

        {notes.length > 0 ? (
          <ul className="stack" style={{ gap: 'var(--sp-8)' }}>
            {notes.map((note) => (
              <NoteCard
                key={note.id}
                strings={strings}
                lang={lang}
                note={note}
                selected={note.id === selectedNoteId}
                onSelect={() => onSelectNote(note)}
                onEdit={() => onStartEdit(note)}
                onDelete={() => onDeleteNote(note)}
                onHover={onHover}
              />
            ))}
          </ul>
        ) : (
          !editor &&
          hasTextLayer && (
            <div className="empty-card">
              <span className="empty-card__glyph">
                <Icon name="note" />
              </span>
              <p className="empty-card__title">
                {strings.notesEmptyTitle(page)}
              </p>
              <p className="empty-card__body">{strings.notesEmptyBody}</p>
            </div>
          )
        )}

        {hasTextLayer && (
          <div className="panel__foot">
            {picking ? (
              <span className="panel__foot-prompt">{strings.notesPickPrompt}</span>
            ) : (
              <span className="spacer" />
            )}
            <button
              type="button"
              className="btn btn--primary btn--sm"
              onClick={onPickWord}
              aria-pressed={picking}
              data-picking={picking ? 'true' : 'false'}
            >
              <Icon name="plus" />
              <span>{strings.notesAddNote}</span>
            </button>
          </div>
        )}
      </div>
    </aside>
  );
}
