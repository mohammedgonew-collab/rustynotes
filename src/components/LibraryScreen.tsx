import { Icon } from './Icon';
import { LibraryThumb } from './LibraryThumb';
import type { UiStrings } from '../i18n/translations';
import type { CloudState, LibraryFolderNode, RecentEntry } from '../bridge';

export interface LibraryScreenProps {
  strings: UiStrings;
  files: RecentEntry[];
  /** When each file last changed on disk, so its cover is asked for again. */
  touch?: Record<string, number>;
  folders: LibraryFolderNode[];
  openPaths: string[];
  busy: boolean;
  onOpenPath: (path: string) => void;
  onOpenFile: () => void;
  /** The Drive folder, or null while its state is still being read. */
  cloud: CloudState | null;
  /** What the cloud side is doing: `refresh`, `all`, `connect`, or one file id. */
  cloudBusy: string | null;
  /** One line about the last cloud action, when it has something to say. */
  cloudNotice: string | null;
  onCloudRefresh: () => void;
  onCloudDownloadAll: () => void;
  onCloudDownload: (fileId: string) => void;
  onCloudForget: (fileId: string) => void;
  onCloudOpen: (path: string) => void;
  onOpenSettings: () => void;
}

/** A size in the units a person reads, with Latin digits in both languages. */
function formatSize(bytes: number): string {
  if (!bytes) return '0 MB';
  const mb = bytes / (1024 * 1024);
  if (mb < 1) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  if (mb < 10) return `${mb.toFixed(1)} MB`;
  return `${Math.round(mb)} MB`;
}

/** The cap the app keeps for one folder, in the same units. */
const FOLDER_LIMIT = 512 * 1024 * 1024;

/**
 * The library as a screen of its own: what the rail's Library button shows.
 * The document stays open behind it, so the Document button brings it back.
 *
 * Two sources share the screen and never look alike: the handouts on this
 * machine, and the Drive folder read from the cloud. A cloud file that has not
 * been downloaded says so on its card, and its card opens nothing.
 */
export function LibraryScreen({
  strings,
  files,
  touch,
  folders,
  openPaths,
  busy,
  onOpenPath,
  onOpenFile,
  cloud,
  cloudBusy,
  cloudNotice,
  onCloudRefresh,
  onCloudDownloadAll,
  onCloudDownload,
  onCloudForget,
  onCloudOpen,
  onOpenSettings,
}: LibraryScreenProps) {
  const loose = files.filter((file) => (file.folder_id ?? null) === null);
  const cloudFiles = cloud?.files ?? [];
  const inCloud = cloudFiles.filter((file) => !file.downloaded).length;
  const somethingToFetch = cloudFiles.some((file) => file.is_pdf && !file.downloaded);
  const working = cloudBusy !== null;

  /* How deep a folder sits, so a nested one is set in from its parent. */
  const depthOf = (folder: LibraryFolderNode): number => {
    let depth = 0;
    let at = folder;
    while (at.parent_id !== null && depth < 12) {
      const parent = folders.find((item) => item.id === at.parent_id);
      if (!parent) break;
      at = parent;
      depth += 1;
    }
    return depth;
  };

  const card = (file: RecentEntry) => (
    <li key={file.path}>
      <button
        type="button"
        className="lib-card"
        data-open={openPaths.includes(file.path)}
        title={file.path}
        onClick={() => onOpenPath(file.path)}
      >
        <LibraryThumb
          path={file.path}
          frameClassName="lib-card__cover"
          touch={touch?.[file.path] ?? 0}
        >
          <span className="lib-file__sheet">
            <span className="lib-file__line" />
            <span className="lib-file__line" />
            <span className="lib-file__line" />
          </span>
        </LibraryThumb>
        <span className="lib-card__name" dir="auto">
          {file.display_name}
        </span>
        <span className="lib-card__meta tnum">
          {strings.recentPages(file.page_count)}
        </span>
      </button>
    </li>
  );

  const cloudSheet = (
    <span className="lib-file__sheet">
      <span className="lib-file__line" />
      <span className="lib-file__line" />
      <span className="lib-file__line" />
    </span>
  );

  const cloudCard = (file: CloudState['files'][number]) => {
    /* A copy that is older than the file in Drive is not "offline": it is here, and it
       is out of date. Saying so is the point, because the copy still opens. */
    const badge = !file.is_pdf
      ? { icon: 'info' as const, label: strings.driveNotPdf, tone: 'blocked' }
      : file.needs_update
        ? { icon: 'download' as const, label: strings.driveUpdate, tone: 'update' }
        : file.downloaded
          ? { icon: 'check' as const, label: strings.driveOffline, tone: 'offline' }
          : { icon: 'cloud' as const, label: strings.driveInCloud, tone: 'cloud' };
    return (
      <li key={file.id}>
        <div
          className="lib-card lib-card--cloud"
          data-tone={badge.tone}
          data-open={file.local_path ? openPaths.includes(file.local_path) : false}
        >
          <button
            type="button"
            className="lib-card__open"
            disabled={!file.is_pdf || !file.downloaded}
            title={!file.is_pdf ? strings.driveNotPdfWhy : file.local_path ?? file.name}
            onClick={() => {
              if (file.local_path) onCloudOpen(file.local_path);
            }}
          >
            {/* A downloaded file has a copy here, so its page can be shown; one
                still in the cloud has nothing local to render. */}
            {file.local_path ? (
              <LibraryThumb
                path={file.local_path}
                frameClassName="lib-card__cover"
                touch={touch?.[file.local_path] ?? 0}
              >
                {cloudSheet}
              </LibraryThumb>
            ) : (
              <span className="lib-card__cover" aria-hidden="true">
                {cloudSheet}
              </span>
            )}
            <span className="lib-card__name" dir="auto">
              {file.name}
            </span>
            <span className="lib-card__meta tnum">
              {file.size ? formatSize(file.size) : ''}
            </span>
          </button>
          <span className="lib-card__badge" data-tone={badge.tone}>
            <Icon name={badge.icon} />
            {badge.label}
          </span>
          {file.is_pdf && (!file.downloaded || file.needs_update) && (
            <button
              type="button"
              className="btn btn--ghost btn--sm lib-card__action"
              onClick={() => onCloudDownload(file.id)}
              disabled={working}
            >
              <Icon
                name={cloudBusy === file.id ? 'spinner' : 'download'}
                className={cloudBusy === file.id ? 'spin' : undefined}
              />
              {cloudBusy === file.id
                ? strings.driveDownloading
                : file.needs_update
                  ? strings.driveUpdateAction
                  : strings.driveDownload}
            </button>
          )}
          {file.downloaded && (
            <button
              type="button"
              className="btn btn--ghost btn--sm lib-card__action"
              onClick={() => onCloudForget(file.id)}
              disabled={working}
            >
              <Icon name="trash" />
              {strings.driveForget}
            </button>
          )}
        </div>
      </li>
    );
  };

  return (
    <section className="library-screen" aria-label={strings.libraryTitle}>
      <header className="library-screen__head">
        <div>
          <h1 className="library-screen__title">{strings.libraryTitle}</h1>
          <p className="library-screen__subtitle">{strings.librarySubtitle}</p>
        </div>
        <button
          type="button"
          className="btn btn--sm"
          onClick={onOpenFile}
          disabled={busy}
        >
          <Icon name={busy ? 'spinner' : 'plus'} className={busy ? 'spin' : undefined} />
          {strings.openPdf}
        </button>
      </header>

      <div className="library-screen__body">
        {files.length === 0 && cloudFiles.length === 0 && (
          <div className="library-screen__empty">
            <span className="home__mark">
              <Icon name="book" />
            </span>
            <h2 className="library-screen__empty-title">{strings.libraryEmpty}</h2>
            <p className="library-screen__empty-body">{strings.homeBody}</p>
          </div>
        )}

        {cloud && (
          <section className="library-screen__group lib-cloud" aria-label={strings.libraryDrive}>
            <h2 className="library-screen__group-title">
              <Icon name="cloud" />
              <span>{strings.libraryDrive}</span>
              {cloud.folder_id && <span className="tnum">{cloudFiles.length}</span>}
              <span className="lib-cloud__tools">
                {cloud.folder_id && (
                  <>
                    <span className="lib-cloud__meta tnum">
                      {strings.driveKept(formatSize(cloud.kept_bytes), formatSize(FOLDER_LIMIT))}
                    </span>
                    <button
                      type="button"
                      className="btn btn--ghost btn--sm btn--icon"
                      onClick={onCloudRefresh}
                      disabled={working}
                      title={strings.driveRefresh}
                      aria-label={strings.driveRefresh}
                    >
                      <Icon
                        name={cloudBusy === 'refresh' ? 'spinner' : 'refresh'}
                        className={cloudBusy === 'refresh' ? 'spin' : undefined}
                      />
                    </button>
                    <button
                      type="button"
                      className="btn btn--sm"
                      onClick={onCloudDownloadAll}
                      disabled={working || !somethingToFetch}
                    >
                      <Icon
                        name={cloudBusy === 'all' ? 'spinner' : 'download'}
                        className={cloudBusy === 'all' ? 'spin' : undefined}
                      />
                      {strings.driveDownloadAll}
                    </button>
                  </>
                )}
              </span>
            </h2>

            {!cloud.folder_id ? (
              <p className="library-screen__group-empty lib-cloud__unlinked">
                {strings.driveUnlinked} {strings.driveUnlinkedHint}{' '}
                <button
                  type="button"
                  className="btn btn--ghost btn--sm"
                  onClick={onOpenSettings}
                >
                  <Icon name="settings" />
                  {strings.settingsTitle}
                </button>
              </p>
            ) : (
              <>
                {cloudNotice && (
                  <p className="lib-cloud__notice" role="status">
                    <Icon name="info" />
                    <span dir="auto">{cloudNotice}</span>
                  </p>
                )}
                {cloudFiles.length === 0 ? (
                  <p className="library-screen__group-empty">{strings.driveEmpty}</p>
                ) : (
                  <>
                    <p className="lib-cloud__count tnum">
                      {strings.driveListed(cloudFiles.length, inCloud)}
                    </p>
                    <ul className="library-screen__grid">{cloudFiles.map(cloudCard)}</ul>
                  </>
                )}
              </>
            )}
          </section>
        )}

        {folders.map((folder) => {
          const inside = files.filter((file) => (file.folder_id ?? null) === folder.id);
          return (
            <section
              key={folder.id}
              className="library-screen__group"
              data-depth={depthOf(folder)}
              style={{ marginInlineStart: `calc(${depthOf(folder)} * var(--sp-12))` }}
            >
              <h2 className="library-screen__group-title">
                <span className="lib-folder__glyph" data-colour={folder.colour ?? 'default'}>
                  <Icon name={(folder.shape as 'folder') ?? 'folder'} />
                </span>
                <span dir="auto">{folder.name}</span>
                {folder.favourite && (
                  <span className="lib-folder__fav" aria-hidden="true">
                    <Icon name="star" />
                  </span>
                )}
                <span className="tnum">{folder.deep_count}</span>
              </h2>
              {inside.length === 0 ? (
                <p className="library-screen__group-empty">{strings.folderEmpty}</p>
              ) : (
                <ul className="library-screen__grid">{inside.map(card)}</ul>
              )}
            </section>
          );
        })}

        {loose.length > 0 && (
          <section className="library-screen__group">
            <h2 className="library-screen__group-title">
              <Icon name="book" />
              <span>{strings.noFolder}</span>
              <span className="tnum">{loose.length}</span>
            </h2>
            <ul className="library-screen__grid">{loose.map(card)}</ul>
          </section>
        )}
      </div>
    </section>
  );
}
