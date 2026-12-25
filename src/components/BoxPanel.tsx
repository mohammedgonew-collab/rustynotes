import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';

/** One face the page's own text layer uses, and how much of the page it covers. */
export type PageFace = {
  name: string;
  /** Point sizes this face appears at, smallest first. */
  sizes: number[];
  /** Characters drawn in this face on this page. */
  chars: number;
};

export interface BoxPanelProps {
  strings: UiStrings;
  lang: 'en' | 'ar';
  /** What the box says now, for the summary line. */
  text: string;
  /** How many lines the box has. */
  lines: number;
  /** Faces used on this page, from its text layer. Empty until it is read. */
  faces: PageFace[];
  /** The file's own verdict per face is not read yet; when it is, it goes here. */
  facesKnown: boolean;
  growth: 'grow' | 'wrap';
  onGrowth: (next: 'grow' | 'wrap') => void;
  onAddText: () => void;
  /** Null when the action does not exist yet, with the reason shown instead. */
  tableReason: string | null;
  imageReason: string | null;
  onSave: () => void;
  busy: boolean;
  onClose: () => void;
}

/**
 * The box's own panel: everything about the box being edited, in the order the work
 * happens - what to add, which faces are on the page, how lines are grouped, how the
 * box takes more text, and save at the bottom.
 *
 * Every control here is wired to something that already works. Where an action does
 * not exist yet the row says so in words rather than looking like a button that did
 * nothing.
 */
export function BoxPanel({
  strings,
  lang,
  text,
  lines,
  faces,
  facesKnown,
  growth,
  onGrowth,
  onAddText,
  tableReason,
  imageReason,
  onSave,
  busy,
  onClose,
}: BoxPanelProps) {
  const summary = text.trim().replace(/\s+/g, ' ');
  return (
    <aside className="boxpanel" aria-label={strings.boxPanelTitle} dir={lang === 'ar' ? 'rtl' : 'ltr'}>
      <header className="boxpanel__head">
        <h2 className="boxpanel__title">{strings.boxPanelTitle}</h2>
        <button type="button" className="boxpanel__close" onClick={onClose} aria-label={strings.closePanel}>
          <Icon name="close" />
        </button>
      </header>

      <p className="boxpanel__summary" title={summary}>
        {summary.length > 90 ? `${summary.slice(0, 90)}…` : summary || strings.boxPanelEmpty}
        <span className="boxpanel__count">
          {lines} {lines === 1 ? strings.boxPanelLine : strings.boxPanelLines}
        </span>
      </p>

      <section className="boxpanel__section">
        <h3 className="boxpanel__label">{strings.boxPanelAdd}</h3>
        <div className="boxpanel__row">
          <button type="button" className="boxpanel__btn" onClick={onAddText}>
            {strings.boxPanelAddText}
          </button>
          <button type="button" className="boxpanel__btn" disabled title={tableReason ?? undefined}>
            {strings.boxPanelAddTable}
          </button>
          <button type="button" className="boxpanel__btn" disabled title={imageReason ?? undefined}>
            {strings.boxPanelAddImage}
          </button>
        </div>
        {tableReason ? <p className="boxpanel__why">{tableReason}</p> : null}
      </section>

      <section className="boxpanel__section">
        <h3 className="boxpanel__label">
          {strings.boxPanelFonts}
          <span className="boxpanel__badge">{faces.length}</span>
        </h3>
        {faces.length === 0 ? (
          <p className="boxpanel__why">{strings.boxPanelFontsPending}</p>
        ) : (
          <ul className="boxpanel__faces">
            {faces.map((face) => (
              <li key={face.name} className="boxpanel__face">
                <span className="boxpanel__facename" title={face.name}>
                  {face.name}
                </span>
                <span className="boxpanel__facesize">
                  {face.sizes.map((size) => `${size}`).join(', ')}pt
                </span>
                <span className="boxpanel__facecount">{face.chars}</span>
              </li>
            ))}
          </ul>
        )}
        {facesKnown ? null : <p className="boxpanel__why">{strings.boxPanelFontsUnclassified}</p>}
      </section>

      <section className="boxpanel__section">
        <h3 className="boxpanel__label">{strings.boxWidthRule}</h3>
        <div className="boxpanel__seg">
          {/* Grow is not here yet: it takes the room the page shows, but the engine's own
              measurement of the grown line refuses the write on a page whose type is set
              wider than its word boxes, so a press would only ever say it could not. It
              comes back when the write lands. Wrap is untouched. */}
          <button
            type="button"
            className="boxpanel__btn"
            aria-pressed={growth === 'wrap'}
            onClick={() => onGrowth('wrap')}
          >
            {strings.boxWrap}
          </button>
        </div>
      </section>

      <footer className="boxpanel__foot">
        <button type="button" className="boxpanel__save" onClick={onSave} disabled={busy}>
          {busy ? strings.boxPanelSaving : strings.boxPanelSave}
        </button>
      </footer>
    </aside>
  );
}
