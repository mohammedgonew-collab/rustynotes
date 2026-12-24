import { useEffect, useState } from 'react';
import type { DragEvent } from 'react';
import { Icon } from './Icon';
import { LibraryThumb } from './LibraryThumb';
import type { IconName } from './Icon';
import type { LibraryFolderNode, RecentEntry } from '../bridge';
import type { UiStrings } from '../i18n/translations';
import { formatOpened } from '../recents';

export type ShellView = 'library' | 'document';

/** The palette a folder can wear. The keys are what the engine stores. */
export const FOLDER_COLOURS = ['amber', 'teal', 'red', 'blue', 'ink'] as const;
/** The glyphs a folder can wear. */
export const FOLDER_SHAPES = ['folder', 'book', 'note', 'tag', 'image'] as const;

type DragItem =
  | { kind: 'folder'; id: number }
  | { kind: 'file'; path: string }
  | null;

export interface SidebarProps {
  strings: UiStrings;
  lang: 'en' | 'ar';
  view: ShellView;
  files: RecentEntry[];
  folders: LibraryFolderNode[];
  openPaths: string[];
  busy: boolean;
  onView: (view: ShellView) => void;
  onOpenFile: () => void;
  onOpenPath: (path: string) => void;
  /** A folder is created where he is looking: inside the selected one, or at
      the top level when nothing is selected. */
  onNewFolder: (parentId: number | null, name: string) => void;
  onRenameFolder: (id: number, name: string) => void;
  onDeleteFolder: (id: number) => void;
  /** The second choice: the folder and every file under it leave the library.
      Nothing on disk is touched. */
  onDeleteFolderWithFiles: (id: number) => void;
  onSetFileFolder: (path: string, folderId: number | null) => void;
  onMoveFolder: (id: number, parentId: number | null) => void;
  /** Its place among its siblings, 0 first: the drag and the menu both land
      here. Nothing on disk moves; this is an order in the app's own list. */
  onSetFolderPosition: (id: number, position: number) => void;
  onSetFolderStyle: (id: number, colour: string | null, shape: string | null) => void;
  onSetFolderFavourite: (id: number, favourite: boolean) => void;
  /** Pull new handouts from the folder, and what the last pull said. */
  onRefreshLibrary: () => void;
  libraryBusy: boolean;
  libraryNote: string | null;
  onPanel: (open: boolean) => void;
  /** Notes already counted for each file, from the recents cache. */
  noteCounts: Record<string, number>;
  searchOpen: boolean;
  panelOpen: boolean;
  onSearch: () => void;
}

/**
 * The shell's left column: one icon rail for the app's places, and the library
 * inside it. Files live in folders here, and the library is the home screen
 * rather than a menu that floats over the page.
 *
 * The folders are the app's own tree, drawn from one library_tree call. They
 * are places inside the app: creating, renaming, colouring or deleting one
 * touches nothing on disk, and the path under each file is where the handout
 * really lives.
 */
export function Sidebar({
  strings,
  lang,
  view,
  files,
  folders,
  openPaths,
  busy,
  onView,
  onOpenFile,
  onOpenPath,
  onNewFolder,
  onRenameFolder,
  onDeleteFolder,
  onDeleteFolderWithFiles,
  onSetFileFolder,
  onMoveFolder,
  onSetFolderPosition,
  onSetFolderStyle,
  onSetFolderFavourite,
  onRefreshLibrary,
  libraryBusy,
  libraryNote,
  onPanel,
  noteCounts,
  searchOpen,
  panelOpen,
  onSearch,
}: SidebarProps) {
  /* Where a new folder goes, and what it is called while it is being typed. */
  const [creating, setCreating] = useState<{ parentId: number | null } | null>(null);
  const [draft, setDraft] = useState('');
  const [renaming, setRenaming] = useState<number | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const [moving, setMoving] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<number[]>([]);
  const [query, setQuery] = useState('');
  /* The row under the keyboard, and the file being peeked at. */
  const [selected, setSelected] = useState<string | null>(null);
  const [peek, setPeek] = useState<string | null>(null);
  /* The folder he is looking at: new folders go inside it. */
  const [current, setCurrent] = useState<number | null>(null);
  /* The folder whose menu is open, and the one waiting for a confirm. */
  const [menuFor, setMenuFor] = useState<number | null>(null);
  const [confirming, setConfirming] = useState<number | null>(null);
  /* What is being dragged, and where it would land. */
  const [drag, setDrag] = useState<DragItem>(null);
  /* Where a dragged thing would land: into a folder, or between two siblings. */
  const [over, setOver] = useState<
    { id: number; zone: 'into' | 'before' | 'after' } | 'unfiled' | null
  >(null);

  useEffect(() => {
    if (!peek) return;
    const onDown = (event: PointerEvent) => {
      const target = event.target as HTMLElement | null;
      if (target && target.closest('.peek')) return;
      setPeek(null);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setPeek(null);
    };
    document.addEventListener('pointerdown', onDown, true);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('pointerdown', onDown, true);
      document.removeEventListener('keydown', onKey);
    };
  }, [peek]);

  /* A folder that was deleted while its menu was open leaves nothing behind. */
  useEffect(() => {
    if (menuFor !== null && !folders.some((folder) => folder.id === menuFor)) setMenuFor(null);
    if (current !== null && !folders.some((folder) => folder.id === current)) setCurrent(null);
    if (confirming !== null && !folders.some((folder) => folder.id === confirming)) {
      setConfirming(null);
    }
  }, [folders, menuFor, current, confirming]);

  /* What the row says under the name: where he got to, how many notes he left,
     and when he last opened it. A file he has never opened says nothing. */
  const statusLine = (file: RecentEntry): string | null => {
    const opened = formatOpened(file.last_opened, lang);
    if (!opened) return null;
    const parts: string[] = [];
    if (file.last_page > 0 && file.page_count > 0) {
      parts.push(strings.pageOf(file.last_page, file.page_count));
    }
    const notes = noteCounts[file.path] ?? 0;
    if (notes > 0) parts.push(strings.peekNotes(notes));
    parts.push(opened);
    return parts.join(' · ');
  };

  /* One click opens a panel; clicking the place you are already on closes it. */
  const showPlace = (next: ShellView) => {
    if (view === next && panelOpen) {
      onPanel(false);
      return;
    }
    onView(next);
    onPanel(true);
  };

  const places: { id: string; icon: IconName; label: string; action: () => void; active: boolean }[] = [
    {
      id: 'library',
      icon: 'book',
      label: strings.libraryTitle,
      action: () => showPlace('library'),
      active: view === 'library',
    },
    {
      id: 'document',
      icon: 'note',
      label: strings.sidebarDocument,
      action: () => showPlace('document'),
      active: view === 'document',
    },
    {
      id: 'search',
      icon: 'search',
      label: strings.railSearch,
      action: onSearch,
      active: searchOpen,
    },
  ];

  const toggleFolder = (id: number) => {
    setCollapsed((list) => (list.includes(id) ? list.filter((item) => item !== id) : [...list, id]));
  };

  const childrenOf = (parent: number | null) =>
    folders
      .filter((folder) => folder.parent_id === parent)
      .sort((a, b) => a.position - b.position || a.id - b.id);

  const byId = (id: number | null) => folders.find((folder) => folder.id === id) ?? null;

  /* "Anatomy / Upper limb", for a menu that has to name a folder on its own. */
  const pathLabel = (id: number): string => {
    const parts: string[] = [];
    let at = byId(id);
    let guard = 0;
    while (at && guard < 12) {
      parts.unshift(at.name);
      at = byId(at.parent_id);
      guard += 1;
    }
    return parts.join(' / ');
  };

  const needle = query.trim().toLowerCase();
  const shown = (list: RecentEntry[]) =>
    needle ? list.filter((file) => file.display_name.toLowerCase().includes(needle)) : list;
  const loose = shown(files.filter((file) => (file.folder_id ?? null) === null));
  const filesIn = (id: number) => shown(files.filter((file) => (file.folder_id ?? null) === id));

  const move = (step: number) => {
    if (order.length === 0) return;
    const at = selected ? order.indexOf(selected) : -1;
    const next = Math.max(0, Math.min(order.length - 1, at + step));
    setSelected(order[next]);
    /* The quick look follows the row he walks to. */
    if (peek) setPeek(order[next]);
  };

  const startRename = (folder: LibraryFolderNode) => {
    setMenuFor(null);
    setRenaming(folder.id);
    setRenameDraft(folder.name);
  };

  const startCreate = () => {
    setCreating({ parentId: current });
    setDraft('');
  };

  /* ------------------------------------------------------------ the drag */

  /* A drop lands one of three ways: between two siblings (an order in the
     list), into a folder (a new parent), or on the Recent header (unfiled). */
  const dropOn = (target: number | null, zone: 'into' | 'before' | 'after' = 'into') => {
    const carried = drag;
    setDrag(null);
    setOver(null);
    if (!carried) return;
    if (carried.kind === 'folder') {
      if (target !== null && zone !== 'into') {
        const parent = byId(target)?.parent_id ?? null;
        const siblings = childrenOf(parent).filter((folder) => folder.id !== carried.id);
        const at = siblings.findIndex((folder) => folder.id === target);
        if (at >= 0) {
          onSetFolderPosition(carried.id, zone === 'after' ? at + 1 : at);
          return;
        }
      }
      /* Into itself, or into something inside it, is the engine's to refuse.
         Its own message says why, and nothing moves. */
      onMoveFolder(carried.id, target);
      return;
    }
    onSetFileFolder(carried.path, target);
  };

  const dropProps = (target: number | null, reorderable = false) => ({
    onDragOver: (event: DragEvent) => {
      if (!drag) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';
      if (target === null) {
        setOver('unfiled');
        return;
      }
      /* A folder dragged over its own sibling is being placed, not nested. */
      if (reorderable && drag.kind === 'folder') {
        const rect = event.currentTarget.getBoundingClientRect();
        const after = event.clientY > rect.top + rect.height / 2;
        setOver({ id: target, zone: after ? 'after' : 'before' });
        return;
      }
      setOver({ id: target, zone: 'into' });
    },
    onDragLeave: () => setOver(null),
    onDrop: (event: DragEvent) => {
      event.preventDefault();
      let zone: 'into' | 'before' | 'after' = 'into';
      if (reorderable && drag?.kind === 'folder' && target !== null) {
        const rect = event.currentTarget.getBoundingClientRect();
        zone = event.clientY > rect.top + rect.height / 2 ? 'after' : 'before';
      }
      dropOn(target, zone);
    },
  });

  const renderFile = (file: RecentEntry) => {
    const done = file.page_count > 0 && file.last_page >= file.page_count;
    const partWay =
      file.page_count > 0 && file.last_page > 1 && file.last_page < file.page_count;
    const state = done ? 'done' : partWay ? 'part' : 'new';
    const stateLabel = done
      ? strings.fileDone
      : partWay
        ? strings.filePartWay
        : undefined;
    return (
      <li key={file.path} className="lib-file" data-open={openPaths.includes(file.path)}>
        <button
          type="button"
          className="lib-file__open"
          data-selected={selected === file.path ? 'true' : 'false'}
          draggable
          onDragStart={(event) => {
            setDrag({ kind: 'file', path: file.path });
            event.dataTransfer.effectAllowed = 'move';
            event.dataTransfer.setData('text/plain', file.display_name);
          }}
          onDragEnd={() => {
            setDrag(null);
            setOver(null);
          }}
          onClick={() => {
            if (selected === file.path) {
              onOpenPath(file.path);
              return;
            }
            setSelected(file.path);
          }}
          onDoubleClick={() => onOpenPath(file.path)}
          onContextMenu={(event) => {
            event.preventDefault();
            setSelected(file.path);
            setPeek(file.path);
          }}
          title={file.path}
          aria-label={`${file.display_name}${stateLabel ? ` — ${stateLabel}` : ''}`}
        >
          <span className="lib-file__state" data-state={state} title={stateLabel} aria-hidden="true">
            {done && <Icon name="check" />}
          </span>
          <span className="lib-file__body">
            <span className="lib-file__name" dir="auto">
              {file.display_name}
            </span>
            <span className="lib-file__meta tnum">
              {statusLine(file)}
            </span>
          </span>
        </button>
        <button
          type="button"
          className="lib-file__move"
          aria-label={strings.moveToFolder}
          title={strings.moveToFolder}
          onClick={() => setMoving(moving === file.path ? null : file.path)}
        >
          <Icon name="folder" />
        </button>
        {moving === file.path && (
          <div className="lib-move" role="menu">
            <button
              type="button"
              className="lib-move__item"
              data-active={(file.folder_id ?? null) === null}
              onClick={() => {
                onSetFileFolder(file.path, null);
                setMoving(null);
              }}
            >
              {strings.noFolder}
            </button>
            {folders.map((folder) => (
              <button
                key={folder.id}
                type="button"
                className="lib-move__item"
                data-active={file.folder_id === folder.id}
                style={{ paddingInlineStart: `calc(var(--sp-8) + ${depthOf(folder)} * var(--sp-8))` }}
                title={pathLabel(folder.id)}
                onClick={() => {
                  onSetFileFolder(file.path, folder.id);
                  setMoving(null);
                }}
              >
                {folder.name}
              </button>
            ))}
          </div>
        )}
      </li>
    );
  };

  /* How deep a folder sits, so the move menu can indent without the tree. */
  function depthOf(folder: LibraryFolderNode): number {
    let depth = 0;
    let at = folder;
    let guard = 0;
    while (at.parent_id !== null && guard < 12) {
      const parent = byId(at.parent_id);
      if (!parent) break;
      at = parent;
      depth += 1;
      guard += 1;
    }
    return depth;
  }

  const renderFolder = (folder: LibraryFolderNode, depth: number) => {
    const inside = filesIn(folder.id);
    const siblings = childrenOf(folder.parent_id);
    const siblingAt = siblings.findIndex((item) => item.id === folder.id);
    const canMoveUp = siblingAt > 0;
    const canMoveDown = siblingAt >= 0 && siblingAt < siblings.length - 1;
    const kids = childrenOf(folder.id);
    const shut = collapsed.includes(folder.id);
    const empty = inside.length === 0 && kids.length === 0;
    return (
      <li
        key={folder.id}
        className="lib-node"
        data-depth={depth}
        data-favourite={folder.favourite}
      >
        <div
          className="lib-folder__head"
          data-selected={current === folder.id}
          data-over={
            over && over !== 'unfiled' && over.id === folder.id ? over.zone : 'false'
          }
          data-menu={menuFor === folder.id}
          style={{ paddingInlineStart: `calc(var(--sp-4) + ${depth} * var(--sp-12))` }}
          draggable={renaming !== folder.id}
          onDragStart={(event) => {
            setDrag({ kind: 'folder', id: folder.id });
            event.dataTransfer.effectAllowed = 'move';
            event.dataTransfer.setData('text/plain', folder.name);
          }}
          onDragEnd={() => {
            setDrag(null);
            setOver(null);
          }}
          {...dropProps(
            folder.id,
            drag?.kind === 'folder' &&
              drag.id !== folder.id &&
              (byId(drag.id)?.parent_id ?? null) === folder.parent_id,
          )}
        >
          <button
            type="button"
            className="lib-folder__toggle"
            aria-expanded={!shut}
            aria-label={shut ? strings.folderExpand : strings.folderCollapse}
            onClick={() => toggleFolder(folder.id)}
          >
            <Icon name="chevron" data-collapsed={shut} />
          </button>
          <button
            type="button"
            className="lib-folder__pick"
            aria-current={current === folder.id ? 'true' : undefined}
            onClick={() => setCurrent(folder.id)}
            onDoubleClick={() => toggleFolder(folder.id)}
          >
            <span className="lib-folder__glyph" data-colour={folder.colour ?? 'default'}>
              <Icon name={(folder.shape as IconName) ?? 'folder'} />
            </span>
            <span className="lib-folder__name" dir="auto">
              {folder.name}
            </span>
            {folder.favourite && (
              <span className="lib-folder__fav" title={strings.folderFavouriteTitle} aria-hidden="true">
                <Icon name="star" />
              </span>
            )}
            <span className="lib-folder__count tnum">{folder.deep_count}</span>
          </button>
          {renaming === folder.id ? (
            <form
              className="lib-folder__rename"
              onSubmit={(event) => {
                event.preventDefault();
                const next = renameDraft.trim();
                if (next && next !== folder.name) onRenameFolder(folder.id, next);
                setRenaming(null);
              }}
            >
              <input
                autoFocus
                value={renameDraft}
                aria-label={strings.renameFolder}
                onChange={(event) => setRenameDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Escape') {
                    event.stopPropagation();
                    setRenaming(null);
                  }
                }}
              />
            </form>
          ) : (
            <button
              type="button"
              className="lib-folder__act"
              aria-label={strings.folderMore}
              aria-haspopup="menu"
              aria-expanded={menuFor === folder.id}
              title={strings.folderMore}
              onClick={() => {
                setMenuFor(menuFor === folder.id ? null : folder.id);
                setConfirming(null);
              }}
            >
              <Icon name="more" />
            </button>
          )}
        </div>

        {menuFor === folder.id && renaming !== folder.id && (
          <div className="lib-menu" role="menu" aria-label={strings.folderMore}>
            <button
              type="button"
              className="lib-menu__item"
              role="menuitem"
              onClick={() => startRename(folder)}
            >
              <Icon name="pencil" />
              <span>{strings.renameFolder}</span>
            </button>
            <button
              type="button"
              className="lib-menu__item"
              role="menuitem"
              onClick={() => {
                onSetFolderFavourite(folder.id, !folder.favourite);
                setMenuFor(null);
              }}
            >
              <Icon name="star" />
              <span>{folder.favourite ? strings.folderUnfavourite : strings.folderFavourite}</span>
            </button>
            {/* The same reorder the drag does, for anyone using the menu. */}
            <button
              type="button"
              className="lib-menu__item"
              role="menuitem"
              disabled={!canMoveUp}
              onClick={() => {
                onSetFolderPosition(folder.id, siblingAt - 1);
                setMenuFor(null);
              }}
            >
              <Icon name="up" />
              <span>{strings.actMoveUp}</span>
            </button>
            <button
              type="button"
              className="lib-menu__item"
              role="menuitem"
              disabled={!canMoveDown}
              onClick={() => {
                onSetFolderPosition(folder.id, siblingAt + 1);
                setMenuFor(null);
              }}
            >
              <Icon name="down" />
              <span>{strings.actMoveDown}</span>
            </button>
            <span className="lib-menu__label">{strings.folderColour}</span>
            <div className="lib-menu__row">
              {FOLDER_COLOURS.map((key) => (
                <button
                  key={key}
                  type="button"
                  className="lib-swatch"
                  data-colour={key}
                  data-active={folder.colour === key}
                  aria-label={strings.folderColourAria(key)}
                  aria-pressed={folder.colour === key}
                  onClick={() =>
                    onSetFolderStyle(folder.id, folder.colour === key ? '' : key, null)
                  }
                />
              ))}
              <button
                type="button"
                className="lib-swatch lib-swatch--none"
                data-active={!folder.colour}
                aria-label={strings.folderLookDefault}
                aria-pressed={!folder.colour}
                onClick={() => onSetFolderStyle(folder.id, '', null)}
              >
                <Icon name="close" />
              </button>
            </div>
            <span className="lib-menu__label">{strings.folderShape}</span>
            <div className="lib-menu__row">
              {FOLDER_SHAPES.map((key) => (
                <button
                  key={key}
                  type="button"
                  className="lib-shape"
                  data-active={folder.shape === key}
                  aria-label={strings.folderShapeAria(key)}
                  aria-pressed={folder.shape === key}
                  onClick={() => onSetFolderStyle(folder.id, null, folder.shape === key ? '' : key)}
                >
                  <Icon name={key as IconName} />
                </button>
              ))}
              <button
                type="button"
                className="lib-shape lib-shape--none"
                data-active={!folder.shape}
                aria-label={strings.folderLookDefault}
                aria-pressed={!folder.shape}
                onClick={() => onSetFolderStyle(folder.id, null, '')}
              >
                <Icon name="close" />
              </button>
            </div>
            <button
              type="button"
              className="lib-menu__item lib-menu__item--danger"
              role="menuitem"
              onClick={() => {
                setMenuFor(null);
                setConfirming(folder.id);
              }}
            >
              <Icon name="trash" />
              <span>{strings.deleteFolder}</span>
            </button>
          </div>
        )}

        {confirming === folder.id && (
          <div className="lib-confirm" role="alertdialog" aria-label={strings.deleteFolder}>
            <p className="lib-confirm__title">
              {strings.folderDeleteAsk}{' '}
              <bdi className="lib-confirm__name" dir="auto">
                &quot;{folder.name}&quot;
              </bdi>
              {strings.folderDeleteMark}
            </p>
            <p className="lib-confirm__body">{strings.folderDeleteBody}</p>
            {/* Two ways out, and the safe one is first: focused, the plain
                button, and what a stray Enter lands on. */}
            <div className="lib-confirm__choices">
              <button
                type="button"
                className="btn btn--sm btn--primary lib-confirm__choice"
                data-choice="keep"
                autoFocus
                onClick={() => {
                  onDeleteFolder(folder.id);
                  setConfirming(null);
                }}
              >
                {strings.folderDeleteKeep}
              </button>
              <button
                type="button"
                className="btn btn--sm btn--danger lib-confirm__choice"
                data-choice="files"
                onClick={() => {
                  onDeleteFolderWithFiles(folder.id);
                  setConfirming(null);
                }}
              >
                {strings.folderDeleteWithFiles(folder.deep_count)}
              </button>
              <p className="lib-confirm__body lib-confirm__body--quiet">
                {strings.folderDeleteBodyWithFiles(folder.deep_count)}
              </p>
            </div>
            <div className="lib-confirm__foot">
              <button type="button" className="btn btn--sm" onClick={() => setConfirming(null)}>
                {strings.cancel}
              </button>
            </div>
          </div>
        )}

        {!shut && (
          <>
            {kids.length > 0 && (
              <ul className="lib-list lib-list--nested">
                {kids.map((child) => renderFolder(child, depth + 1))}
              </ul>
            )}
            {(inside.length > 0 || (empty && creating?.parentId !== folder.id)) && (
              <ul className="lib-list">
                {inside.length === 0 ? (
                  <li className="lib-empty" style={{ paddingInlineStart: `calc(${depth + 1} * var(--sp-12))` }}>
                    {strings.folderEmpty}
                  </li>
                ) : (
                  inside.map(renderFile)
                )}
              </ul>
            )}
          </>
        )}

        {creating?.parentId === folder.id && (
          <div className="lib__new" style={{ paddingInlineStart: `calc(${depth + 1} * var(--sp-12))` }}>
            <form
              onSubmit={(event) => {
                event.preventDefault();
                const name = draft.trim();
                if (name) onNewFolder(folder.id, name);
                setCreating(null);
                setDraft('');
              }}
            >
              <input
                autoFocus
                value={draft}
                placeholder={strings.folderName}
                aria-label={strings.folderName}
                onChange={(event) => setDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Escape') {
                    event.stopPropagation();
                    setCreating(null);
                  }
                }}
              />
              <button type="submit" className="btn btn--sm">
                {strings.createFolder}
              </button>
            </form>
          </div>
        )}
      </li>
    );
  };

  /* The order the file rows are drawn in, so the arrow keys can walk it. */
  const order: string[] = [];
  {
    const walk = (parent: number | null) => {
      for (const folder of childrenOf(parent)) {
        order.push(...filesIn(folder.id).map((file) => file.path));
        walk(folder.id);
      }
    };
    order.push(...loose.map((file) => file.path));
    walk(null);
  }

  const selectedFolder = byId(current);
  const target = selectedFolder ? selectedFolder.name : null;

  return (
    <aside
      className="shell__side"
      data-panel={panelOpen ? 'open' : 'hidden'}
      onKeyDown={(event) => {
        if (event.key === 'ArrowDown') {
          event.preventDefault();
          move(1);
        } else if (event.key === 'ArrowUp') {
          event.preventDefault();
          move(-1);
        } else if (event.key === ' ' && selected && !peek) {
          event.preventDefault();
          setPeek(selected);
        } else if (event.key === 'Enter' && selected && !peek) {
          event.preventDefault();
          onOpenPath(selected);
        } else if (event.key === 'Escape' && peek) {
          event.preventDefault();
          setPeek(null);
        } else if (event.key === 'Escape' && menuFor !== null) {
          event.preventDefault();
          setMenuFor(null);
        }
      }}
    >
      <nav className="shell__rail" aria-label={strings.shellAria}>
        {places.map((place) => (
          <button
            key={place.id}
            type="button"
            className="shell__place"
            data-place={place.id}
            data-active={place.active}
            aria-current={place.active ? 'page' : undefined}
            aria-label={place.label}
            title={place.label}
            onClick={place.action}
          >
            <Icon name={place.icon} />
            <span className="shell__place-label">{place.label}</span>
          </button>
        ))}
        <span className="shell__rail-gap" />
        <button
          type="button"
          className="shell__place"
          aria-label={strings.openPdf}
          title={strings.openPdf}
          disabled={busy}
          onClick={onOpenFile}
        >
          <Icon name={busy ? 'spinner' : 'plus'} className={busy ? 'spin' : undefined} />
          <span className="shell__place-label">{strings.openPdf}</span>
        </button>
      </nav>

      <div className="shell__panel" tabIndex={-1}>
        <div className="lib__head">
          <h2 className="lib__title">{strings.libraryTitle}</h2>
          <span className="lib__head-actions">
            <button
              type="button"
              className="btn btn--ghost btn--sm btn--icon"
              aria-label={strings.libraryRefresh}
              title={strings.libraryRefresh}
              disabled={libraryBusy}
              onClick={onRefreshLibrary}
            >
              <Icon name={libraryBusy ? 'spinner' : 'rotate'} className={libraryBusy ? 'spin' : undefined} />
            </button>
            <button
              type="button"
              className="btn btn--ghost btn--sm btn--icon"
              aria-label={target ? strings.folderNewInside(target) : strings.newFolder}
              title={target ? strings.folderNewInside(target) : strings.newFolder}
              onClick={startCreate}
            >
              <Icon name="plus" />
            </button>
          </span>
        </div>

        {libraryNote && (
          <p className="lib__note" role="status">
            {libraryNote}
          </p>
        )}

        <div className="lib__filter">
          <Icon name="search" />
          <input
            type="search"
            value={query}
            placeholder={strings.filterFiles}
            aria-label={strings.filterFiles}
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>

        {creating?.parentId === null && (
          <div className="lib__new">
            <form
              onSubmit={(event) => {
                event.preventDefault();
                const name = draft.trim();
                if (name) onNewFolder(null, name);
                setCreating(null);
                setDraft('');
              }}
            >
              <input
                autoFocus
                value={draft}
                placeholder={strings.folderName}
                aria-label={strings.folderName}
                onChange={(event) => setDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Escape') {
                    event.stopPropagation();
                    setCreating(null);
                  }
                }}
              />
              <button type="submit" className="btn btn--sm">
                {strings.createFolder}
              </button>
            </form>
          </div>
        )}

        <div className="lib__scroll">
          <section className="lib-folder lib-folder--loose">
            <div
              className="lib-folder__head lib-folder__head--loose"
              data-over={over === 'unfiled'}
              {...dropProps(null)}
            >
              <span className="lib-folder__toggle lib-folder__toggle--static">
                <span className="lib-folder__name">{strings.recentHeading}</span>
                <span className="lib-folder__count tnum">{loose.length}</span>
              </span>
            </div>
            <ul className="lib-list">
              {loose.length === 0 ? (
                <li className="lib-empty">{strings.libraryEmpty}</li>
              ) : (
                loose.map(renderFile)
              )}
            </ul>
          </section>

          <ul className="lib-tree" aria-label={strings.libraryTitle}>
            {childrenOf(null).map((folder) => renderFolder(folder, 0))}
          </ul>
        </div>
      </div>

      {peek && (() => {
        const file = files.find((entry) => entry.path === peek);
        if (!file) return null;
        const notes = noteCounts[file.path] ?? 0;
        return (
          <div className="peek" role="dialog" aria-label={strings.quickLook}>
            <span className="peek__name" dir="auto">
              {file.display_name}
            </span>
            <LibraryThumb path={file.path} frameClassName="peek__page" width={360}>
              <span className="peek__placeholder">
                <Icon name="book" />
              </span>
            </LibraryThumb>
            <span className="peek__meta tnum">
              {strings.peekMeta('—', file.page_count, notes)}
            </span>
            <div className="peek__foot">
              <button type="button" className="btn btn--sm" onClick={() => setPeek(null)}>
                {strings.peekClose}
              </button>
              <button
                type="button"
                className="btn btn--primary btn--sm"
                onClick={() => {
                  setPeek(null);
                  onOpenPath(file.path);
                }}
              >
                <Icon name="book" />
                <span>{strings.peekOpen}</span>
              </button>
            </div>
          </div>
        );
      })()}
    </aside>
  );
}
