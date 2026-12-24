import { useEffect, useRef } from 'react';
import { Icon } from './Icon';
import type { LibraryReport, SearchHit, SearchReport } from '../bridge';
import type { UiStrings } from '../i18n/translations';

export interface SearchPanelProps {
  strings: UiStrings;
  query: string;
  hits: SearchHit[];
  searching: boolean;
  activeIndex: number;
  onQuery: (value: string) => void;
  onPick: (hit: SearchHit, index: number) => void;
  onClose: () => void;
  /** This handout, or every PDF in the handouts folder. */
  scope: 'document' | 'library';
  onScope: (scope: 'document' | 'library') => void;
  /** What the last document search reported, for counts and truncation. */
  report: SearchReport | null;
  library: LibraryReport | null;
  libraryBusy: boolean;
  onPickLibrary: (file: LibraryReport['matches'][number], hit: SearchHit) => void;
}

/** Document search: type, get hits for the whole handout, click one to jump. */
export function SearchPanel({
  strings,
  query,
  hits,
  searching,
  activeIndex,
  onQuery,
  onPick,
  onClose,
  scope,
  onScope,
  report,
  library,
  libraryBusy,
  onPickLibrary,
}: SearchPanelProps) {
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  return (
    <div className="search-panel" role="dialog" aria-label={strings.searchTitle}>
      <div className="search-panel__field">
        <Icon name="search" />
        <input
          ref={inputRef}
          className="search-panel__input"
          type="text"
          value={query}
          placeholder={strings.searchPlaceholder}
          aria-label={strings.searchPlaceholder}
          onChange={(event) => onQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Escape') {
              event.stopPropagation();
              onClose();
            }
            if (event.key === 'Enter' && hits.length > 0) {
              event.preventDefault();
              const next = (activeIndex + 1) % hits.length;
              onPick(hits[next], next);
            }
          }}
        />
        <button
          type="button"
          className="btn btn--ghost btn--sm btn--icon"
          onClick={onClose}
          aria-label={strings.closeSearch}
          title={strings.closeSearch}
        >
          <Icon name="close" />
        </button>
      </div>

      <div className="seg search-panel__scope" role="group" aria-label={strings.searchScopeTitle}>
        <button
          type="button"
          className="seg__btn"
          aria-pressed={scope === 'document'}
          onClick={() => onScope('document')}
        >
          {strings.searchScopeDocument}
        </button>
        <button
          type="button"
          className="seg__btn"
          aria-pressed={scope === 'library'}
          onClick={() => onScope('library')}
        >
          {strings.searchScopeLibrary}
        </button>
      </div>

      <div className="search-panel__body">
        {query.trim().length < 2 && (
          <p className="search-panel__hint">{strings.searchHint}</p>
        )}
        {query.trim().length >= 2 && searching && (
          <p className="search-panel__hint">{strings.searching}</p>
        )}
        {scope === 'document' && query.trim().length >= 2 && !searching && hits.length === 0 && (
          <p className="search-panel__hint">
            {report && report.pages_without_text > 0
              ? strings.searchNoResultsNoText(report.pages_without_text)
              : strings.searchNoResults}
          </p>
        )}
        {scope === 'library' && libraryBusy && (
          <p className="search-panel__hint">{strings.searchingLibrary}</p>
        )}
        {scope === 'library' && !libraryBusy && library && (
          <div className="search-library">
            <p className="search-panel__count tnum">
              {strings.searchLibrarySummary(library.total_matches, library.files_with_matches)}
            </p>
            {library.matches.map((file) => (
              <section className="search-library__file" key={file.path}>
                <h3 className="search-library__name">
                  <span className="search-library__title">{file.name}</span>
                  <span className="search-library__count tnum">{file.match_count}</span>
                </h3>
                <ul className="search-panel__list">
                  {file.hits.map((hit) => (
                    <li key={`${hit.page_index}-${hit.word_index}`}>
                      <button
                        type="button"
                        className="search-hit"
                        onClick={() => onPickLibrary(file, hit)}
                      >
                        <span className="search-hit__page tnum">{hit.page_index + 1}</span>
                        <span className="search-hit__snippet" dir="auto">
                          {hit.snippet}
                        </span>
                        {hit.kind === 'note' && (
                          <span className="search-hit__kind">{strings.searchKindNote}</span>
                        )}
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            ))}
            {library.truncated && (
              <p className="search-panel__hint">{strings.searchTruncated}</p>
            )}
            {library.failures.length > 0 && (
              <details className="search-library__failures">
                <summary>{strings.searchFailures(library.failures.length)}</summary>
                <ul>
                  {library.failures.map((failure) => (
                    <li key={failure.path}>
                      <span className="search-library__failname">{failure.name}</span>
                      <span className="search-library__failreason" dir="auto">
                        {failure.error}
                      </span>
                    </li>
                  ))}
                </ul>
              </details>
            )}
          </div>
        )}
        {scope === 'document' && report && report.truncated && (
          <p className="search-panel__hint tnum">{strings.searchTruncatedCount(report.total_matches)}</p>
        )}
        {scope === 'document' && hits.length > 0 && (
          <>
            <p className="search-panel__count">
              {strings.searchResults(hits.length)}
            </p>
            <ul className="search-panel__list">
              {hits.map((hit, index) => (
                <li key={`${hit.page_index}-${hit.word_index}`}>
                  <button
                    type="button"
                    className="search-hit"
                    data-active={index === activeIndex}
                    onClick={() => onPick(hit, index)}
                  >
                    <span className="search-hit__page tnum">
                      {hit.page_index + 1}
                    </span>
                    <span className="search-hit__snippet" dir="auto">
                      {hit.snippet}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </>
        )}
      </div>
    </div>
  );
}
