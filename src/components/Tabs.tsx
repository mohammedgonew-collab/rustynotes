import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';

export interface TabsProps {
  strings: UiStrings;
  tabs: string[];
  active: string | null;
  /** The tab whose file is being opened right now, or null. */
  busyPath?: string | null;
  onSelect: (path: string) => void;
  onClose: (path: string) => void;
  onOpen: () => void;
}

/**
 * Open files in one window. The session underneath holds one document at a
 * time; whether a tab waits its turn or is kept loaded beside it is the
 * reader's setting, so the tab says when it is being opened either way.
 */
export function Tabs({
  strings,
  tabs,
  active,
  busyPath,
  onSelect,
  onClose,
  onOpen,
}: TabsProps) {
  const name = (path: string) => path.split(/[\\/]/).pop() ?? path;

  return (
    <div className="tabs" role="tablist" aria-label={strings.tabsAria}>
      {tabs.map((path) => (
        <div
          key={path}
          className="tab"
          data-active={path === active}
          data-busy={path === busyPath}
          role="tab"
          aria-selected={path === active}
          aria-busy={path === busyPath || undefined}
        >
          <button
            type="button"
            className="tab__label"
            title={path === busyPath ? strings.tabReloading : path}
            onClick={() => onSelect(path)}
          >
            {path === busyPath && (
              <Icon
                name="spinner"
                className="spin tab__spin"
                aria-hidden="true"
              />
            )}
            <span dir="auto">{name(path)}</span>
          </button>
          <button
            type="button"
            className="tab__close"
            aria-label={`${strings.closeTab} ${name(path)}`}
            title={strings.closeTab}
            onClick={() => onClose(path)}
          >
            <Icon name="close" />
          </button>
        </div>
      ))}
      <button
        type="button"
        className="tab tab--new"
        aria-label={strings.openPdf}
        title={strings.openPdf}
        onClick={onOpen}
      >
        <Icon name="plus" />
      </button>
    </div>
  );
}
