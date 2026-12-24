import { Icon } from './Icon';
import type { IconName } from './Icon';
import type { UiStrings } from '../i18n/translations';

export type PageOp =
  | 'rotate'
  | 'move'
  | 'delete'
  | 'insert'
  | 'merge'
  | 'cover'
  | 'image';

/* Page operations live in the selection bar and the rail now; what stays here
   is what draws on the page itself. */
const OPS: { op: PageOp; icon: IconName }[] = [
  { op: 'cover', icon: 'cover' },
  { op: 'image', icon: 'image' },
];

export interface EditRailProps {
  strings: UiStrings;
  active: PageOp | null;
  onSelect: (op: PageOp) => void;
}

/**
 * Edit-mode tools that mark the page: a cover rectangle and a placed image.
 * Both write through Rust immediately; page reordering is plan state and
 * lives on the rail's selection bar instead.
 */
export function EditRail({ strings, active, onSelect }: EditRailProps) {
  const label: Record<PageOp, string> = {
    rotate: strings.opRotate,
    move: strings.opMove,
    delete: strings.opDelete,
    insert: strings.opInsert,
    merge: strings.opMerge,
    cover: strings.opCover,
    image: strings.opImage,
  };

  return (
    <div
      className="tool-rail"
      role="toolbar"
      aria-label={strings.modeEdit}
      title={strings.editRailHint}
    >
      {OPS.map((entry) => (
        <button
          key={entry.op}
          type="button"
          className="rail-btn"
          data-active={active === entry.op}
          aria-pressed={active === entry.op}
          aria-label={label[entry.op]}
          title={label[entry.op]}
          onClick={() => onSelect(entry.op)}
        >
          <Icon name={entry.icon} />
        </button>
      ))}
    </div>
  );
}