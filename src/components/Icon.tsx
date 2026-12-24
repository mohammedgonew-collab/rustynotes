import type { ReactNode, SVGProps } from 'react';

/**
 * RustyNotes' own icon set.
 *
 * Drawn for this app on a 24x24 grid, one stroke weight, rounded joins, no
 * borrowed icon library: an open book with a marked line for the brand, an
 * open folder, a tray-arrow for export, a side-panel glyph, sliders for
 * settings, and one glyph per note kind.
 */
export type IconName =
  | 'book'
  | 'folder'
  | 'export'
  | 'chevron'
  | 'minus'
  | 'plus'
  | 'panel'
  | 'settings'
  | 'close'
  | 'pencil'
  | 'trash'
  | 'note'
  | 'highlight'
  | 'question'
  | 'tag'
  | 'check'
  | 'info'
  | 'spinner'
  | 'cursor'
  | 'pen'
  | 'text'
  | 'rotate'
  | 'cover'
  | 'search'
  | 'image'
  | 'up'
  | 'down'
  | 'grip'
  | 'clock'
  | 'window-min'
  | 'window-max'
  | 'expand'
  | 'star'
  | 'more'
  | 'cloud'
  | 'download'
  | 'refresh';

const GLYPHS: Record<IconName, ReactNode> = {
  book: (
    <>
      <path d="M12 7.3v12.2" />
      <path d="M12 7.3C10.6 6.1 8.6 5.4 6 5.4H3.6v11.3H6c2.6 0 4.6.6 6 1.8 1.4-1.2 3.4-1.8 6-1.8h2.4V5.4H18c-2.6 0-4.6.7-6 1.9Z" />
      <path d="M6.6 9.7h2.6" strokeWidth="2.4" />
    </>
  ),
  folder: (
    <>
      <path d="M4 8.6V6.9C4 5.9 4.8 5 5.9 5h3c.5 0 1 .2 1.4.6L11.6 7h6.5c1 0 1.9.9 1.9 1.9v1.5" />
      <path d="M4 8.6h14.1c1.2 0 2 1.1 1.7 2.2l-1.4 6.9c-.2.8-.9 1.3-1.7 1.3H6.4c-1.1 0-1.9-.9-1.8-2l.4-6.4c0-1.1.9-2 2-2Z" />
    </>
  ),
  export: (
    <>
      <path d="M12 3.9v9.5" />
      <path d="M8.5 6.9 12 3.4l3.5 3.5" />
      <path d="M4.6 14.4v3.2c0 1.4 1.1 2.5 2.5 2.5h9.8c1.4 0 2.5-1.1 2.5-2.5v-3.2" />
    </>
  ),
  chevron: <path d="M14.6 5.8 8.4 12l6.2 6.2" />,
  clock: (
    <>
      <circle cx="12" cy="12" r="8.2" />
      <path d="M12 7.4V12l3.1 1.9" />
    </>
  ),
  minus: <path d="M5.5 12h13" />,
  plus: <path d="M12 5.5v13M5.5 12h13" />,
  panel: (
    <>
      <rect x="3.4" y="4.4" width="17.2" height="15.2" rx="2.6" />
      <path d="M14.4 4.4v15.2" />
      <path d="M6.6 9.2h4.6M6.6 12h4.6M6.6 14.8h3.2" />
    </>
  ),
  settings: (
    <>
      <path d="M4 7.6h8.2M17.6 7.6H20" />
      <path d="M4 16.4h2.6M11.6 16.4H20" />
      <circle cx="14.9" cy="7.6" r="2.3" />
      <circle cx="9.1" cy="16.4" r="2.3" />
    </>
  ),
  close: <path d="M6.6 6.6 17.4 17.4M17.4 6.6 6.6 17.4" />,
  pencil: (
    <>
      <path d="M4.6 19.4l.9-4.2L15.9 4.8a2.2 2.2 0 0 1 3.1 0l.2.2a2.2 2.2 0 0 1 0 3.1L8.8 18.5z" />
      <path d="M14.4 6.3l3.3 3.3" />
    </>
  ),
  trash: (
    <>
      <path d="M4.6 7h14.8" />
      <path d="M9.6 7V5.5c0-.6.5-1 1-1h2.8c.6 0 1 .4 1 1V7" />
      <path d="M6.6 7l.8 11.2c.1.9.8 1.6 1.7 1.6h5.8c.9 0 1.6-.7 1.7-1.6L17.4 7" />
      <path d="M10.6 10.8v5M13.4 10.8v5" />
    </>
  ),
  note: (
    <>
      <path d="M13.9 3.8H7.3c-.9 0-1.6.7-1.6 1.6v13.2c0 .9.7 1.6 1.6 1.6h9.4c.9 0 1.6-.7 1.6-1.6V8z" />
      <path d="M13.9 3.8V8h4.4" />
      <path d="M9 12.6h6M9 16.1h4" />
    </>
  ),
  highlight: (
    <>
      <path d="M14.1 4.5a2 2 0 0 1 2.8 0l2.6 2.6a2 2 0 0 1 0 2.8l-7.8 7.8-5.5 1.5 1.4-5.5z" />
      <path d="M12.8 5.8l5.4 5.4" />
    </>
  ),
  question: (
    <>
      <path d="M20.2 11.9c0 3.5-3.7 6.4-8.2 6.4-.9 0-1.9-.1-2.7-.4L4.6 19.6l1.2-3.3c-1.3-1.2-2.1-2.7-2.1-4.4 0-3.5 3.8-6.4 8.3-6.4s8.2 2.9 8.2 6.4Z" />
      <path d="M9.7 9.6a2.4 2.4 0 0 1 4.7.6c0 1.6-2.3 1.7-2.3 3.3" />
      <path d="M12.1 16.2v.1" strokeWidth="2.2" />
    </>
  ),
  tag: (
    <>
      <path d="M11.7 4.5h7.3a.5.5 0 0 1 .5.5v7.3a1 1 0 0 1-.3.7l-6.6 6.6a1 1 0 0 1-1.4 0l-6-6a1 1 0 0 1 0-1.4l6.5-6.6a1 1 0 0 1 .8-.3Z" />
      <circle cx="15.9" cy="8.1" r="1.2" />
    </>
  ),
  check: <path d="M5.2 12.4 9.8 17 19 7.6" />,
  info: (
    <>
      <circle cx="12" cy="12" r="8.4" />
      <path d="M12 11.2v5" />
      <path d="M12 8v.1" strokeWidth="2.2" />
    </>
  ),
  spinner: <path d="M12 3.6a8.4 8.4 0 1 1-8.4 8.4" />,
  cursor: (
    <>
      <path d="M6.4 3.8 18.9 12l-6.1 1.1 2.6 6.2-2.5 1-2.5-6.3-4 3.4z" />
    </>
  ),
  pen: (
    <>
      <path d="M12 20.6 6.4 12.5V7.1L12 3.4l5.6 3.7v5.4z" />
      <path d="M12 20.6v-7.4" />
      <circle cx="12" cy="11.1" r="1.1" />
    </>
  ),
  text: (
    <>
      <path d="M5 6.6V4.8h14v1.8" />
      <path d="M12 4.8v14.4" />
      <path d="M9.3 19.2h5.4" />
    </>
  ),
  image: (
    <>
      <rect x="3.8" y="5.4" width="16.4" height="13.2" rx="2.2" />
      <circle cx="9" cy="10.2" r="1.5" />
      <path d="M4.4 16.6 9.8 12l4 3.4 2.6-2.2 3.2 2.8" />
    </>
  ),
  search: (
    <>
      <circle cx="10.8" cy="10.8" r="6.4" />
      <path d="M15.6 15.6 20.4 20.4" />
    </>
  ),
  rotate: (
    <>
      <path d="M19.4 12a7.4 7.4 0 1 1-2.2-5.2" />
      <path d="M19.8 4.4v4.2h-4.2" />
    </>
  ),
  cover: (
    <>
      <rect x="4.2" y="5.6" width="15.6" height="12.8" rx="1.6" />
      <path d="M4.2 9.6h15.6M4.2 14.4h15.6" strokeWidth="3.2" />
    </>
  ),
  up: (
    <>
      <path d="M12 19.4V5.2" />
      <path d="M6.4 10.4 12 4.8l5.6 5.6" />
    </>
  ),
  down: (
    <>
      <path d="M12 4.6v14.2" />
      <path d="M6.4 13.6 12 19.2l5.6-5.6" />
    </>
  ),
  'window-min': <path d="M6 12h12" />,
  'window-max': <rect x="6.5" y="6.5" width="11" height="11" rx="1.4" />,
  expand: <path d="M9 4H4v5M15 20h5v-5M20 9V4h-5M4 15v5h5" />,
  cloud: (
    <>
      <path d="M7.6 18.4h9.1c2.1 0 3.7-1.6 3.7-3.6s-1.6-3.6-3.7-3.6c-.2-2.4-2.2-4.3-4.7-4.3-2.4 0-4.4 1.8-4.7 4.1-1.6.2-2.9 1.5-2.9 3.2 0 1.8 1.4 3.2 3.2 3.2Z" />
      <path d="M12 10.9v5.6" />
      <path d="M9.9 14.5 12 16.6l2.1-2.1" />
    </>
  ),
  download: (
    <>
      <path d="M12 4.2v9.6" />
      <path d="M8.3 10.6 12 14.3l3.7-3.7" />
      <path d="M5.2 15.8v2.1c0 1.1.9 2 2 2h9.6c1.1 0 2-.9 2-2v-2.1" />
    </>
  ),
  refresh: (
    <>
      <path d="M19.4 12a7.4 7.4 0 1 1-2.2-5.2" />
      <path d="M19.6 4.6v4.2h-4.2" />
    </>
  ),
  star: (
    <path d="M12 4.2l2.4 4.9 5.4.8-3.9 3.8.9 5.4-4.8-2.5-4.8 2.5.9-5.4L4.2 9.9l5.4-.8z" />
  ),
  more: (
    <>
      <circle cx="6.2" cy="12" r="1.2" />
      <circle cx="12" cy="12" r="1.2" />
      <circle cx="17.8" cy="12" r="1.2" />
    </>
  ),
  grip: (
    <>
      <circle cx="9.4" cy="7" r="1.1" />
      <circle cx="14.6" cy="7" r="1.1" />
      <circle cx="9.4" cy="12" r="1.1" />
      <circle cx="14.6" cy="12" r="1.1" />
      <circle cx="9.4" cy="17" r="1.1" />
      <circle cx="14.6" cy="17" r="1.1" />
    </>
  ),
};

export interface IconProps extends Omit<SVGProps<SVGSVGElement>, 'name'> {
  name: IconName;
  /** Extra classes, e.g. `icon--mirror` for direction-bearing glyphs in RTL. */
  className?: string;
}

export function Icon({ name, className, ...rest }: IconProps) {
  return (
    <svg
      viewBox="0 0 24 24"
      className={className ? `icon ${className}` : 'icon'}
      aria-hidden="true"
      focusable="false"
      {...rest}
    >
      {GLYPHS[name]}
    </svg>
  );
}

/** The glyph that stands for each note kind, shared by badges and markers. */
export const KIND_ICON = {
  note: 'note',
  highlight: 'highlight',
  question: 'question',
} as const;
