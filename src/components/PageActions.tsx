import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';

export interface PageActionsProps {
  strings: UiStrings;
  count: number;
  onRotate: (delta: 90 | -90) => void;
  onMove: (delta: -1 | 1) => void;
  onInsert: () => void;
  onDelete: () => void;
  onClear: () => void;
}

/**
 * What you can do to the pages you picked. Every button writes to the pending
 * plan; none of them touches the open document.
 */
export function PageActions({
  strings,
  count,
  onRotate,
  onMove,
  onInsert,
  onDelete,
  onClear,
}: PageActionsProps) {
  return (
    <div className="page-actions" role="toolbar" aria-label={strings.pageActionsAria}>
      <span className="page-actions__count tnum">
        {strings.selectionCount(count)}
      </span>
      <span className="page-actions__rule" aria-hidden="true" />
      <button
        type="button"
        className="rail-btn"
        title={strings.actRotateLeft}
        aria-label={strings.actRotateLeft}
        onClick={() => onRotate(-90)}
      >
        <Icon name="rotate" className="icon--flip" />
      </button>
      <button
        type="button"
        className="rail-btn"
        title={strings.actRotateRight}
        aria-label={strings.actRotateRight}
        onClick={() => onRotate(90)}
      >
        <Icon name="rotate" />
      </button>
      <span className="page-actions__rule" aria-hidden="true" />
      <button
        type="button"
        className="rail-btn"
        title={strings.actMoveUp}
        aria-label={strings.actMoveUp}
        onClick={() => onMove(-1)}
      >
        <Icon name="up" />
      </button>
      <button
        type="button"
        className="rail-btn"
        title={strings.actMoveDown}
        aria-label={strings.actMoveDown}
        onClick={() => onMove(1)}
      >
        <Icon name="down" />
      </button>
      <span className="page-actions__rule" aria-hidden="true" />
      <button
        type="button"
        className="rail-btn"
        title={strings.actInsert}
        aria-label={strings.actInsert}
        onClick={onInsert}
      >
        <Icon name="plus" />
      </button>
      <button
        type="button"
        className="rail-btn rail-btn--danger"
        title={strings.actDelete}
        aria-label={strings.actDelete}
        onClick={onDelete}
      >
        <Icon name="trash" />
      </button>
      <span className="page-actions__rule" aria-hidden="true" />
      <button
        type="button"
        className="rail-btn"
        title={strings.clearSelection}
        aria-label={strings.clearSelection}
        onClick={onClear}
      >
        <Icon name="close" />
      </button>
    </div>
  );
}
