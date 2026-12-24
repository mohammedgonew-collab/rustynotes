/* ==========================================================================
   Commands: the one list buttons are declared from
   --------------------------------------------------------------------------
   A command is a thing the app can do, described once: its id, its glyph, the
   words it shows, whether it is available, and the work it runs. A surface
   renders a list of commands; it does not know what any of them do.

   This is the seam a plugin would use later. A plugin adds a command object
   to a list and a surface picks it up; nothing in the button markup changes.
   The page tools and the tool rail already declare themselves this way; the
   document actions in the footer are here now too.
   ========================================================================== */

import type { IconName } from '../components/Icon';
import type { UiStrings } from '../i18n/translations';

export interface CommandSpec {
  /** Stable id, used as the React key and for anything that targets a button. */
  id: string;
  icon: IconName;
  /** Visible text. */
  label: string;
  /** Hover title, when it says more than the label. */
  title: string;
  /** Spoken label, when it has to carry state the visible text does not. */
  ariaLabel: string;
  /** The one command that is the bar's main action. */
  tone?: 'primary';
  /** A toggle that is currently on. */
  active?: boolean;
  disabled?: boolean;
  /** A dot on the button, for "this page needs it". */
  badge?: boolean;
  run: () => void;
}

export interface DocumentCommandInput {
  strings: UiStrings;
  busy: boolean;
  /** True while a page plan is pending and no command can apply it yet. */
  exportBlocked: boolean;
  exportBlockedReason: string;
  picturesOpen: boolean;
  versionsOpen: boolean;
  ocrOpen: boolean;
  /** True when the page in view still has no text of its own. */
  ocrNeedsHere: boolean;
  /** False when the engine cannot run in this install. */
  ocrAvailable: boolean;
  ocrReason: string | null;
  onPictures: () => void;
  onVersions: () => void;
  onOcr: () => void;
  onPageTools: () => void;
  onCompress: () => void;
  onExport: () => void;
}

/**
 * The footer's document actions, in the order they sit in the bar. One list:
 * the bar renders whatever comes back, so adding an action is a line here.
 */
export function documentCommands(input: DocumentCommandInput): CommandSpec[] {
  const { strings } = input;
  return [
    {
      id: 'pictures',
      icon: 'image',
      label: strings.picturesAction,
      title: strings.picturesTitle,
      ariaLabel: strings.picturesTitle,
      active: input.picturesOpen,
      disabled: input.busy,
      run: input.onPictures,
    },
    {
      id: 'versions',
      icon: 'clock',
      label: strings.versionsAction,
      title: strings.versionsSubtitle,
      ariaLabel: strings.versionsTitle,
      active: input.versionsOpen,
      disabled: input.busy,
      run: input.onVersions,
    },
    {
      id: 'ocr',
      icon: 'panel',
      label: strings.ocrAction,
      title: !input.ocrAvailable
        ? (input.ocrReason ?? strings.ocrUnavailable)
        : input.ocrNeedsHere
          ? strings.ocrHereNeeds
          : strings.ocrTitle,
      ariaLabel: !input.ocrAvailable
        ? `${strings.ocrAction} · ${strings.ocrUnavailable}`
        : input.ocrNeedsHere
          ? `${strings.ocrAction} · ${strings.ocrHereNeeds}`
          : strings.ocrAction,
      active: input.ocrOpen,
      disabled: input.busy,
      badge: input.ocrNeedsHere && input.ocrAvailable,
      run: input.onOcr,
    },
    {
      id: 'page-tools',
      icon: 'panel',
      label: strings.pageToolsAction,
      title: strings.pageToolsTitle,
      ariaLabel: strings.pageToolsTitle,
      disabled: input.busy,
      run: input.onPageTools,
    },
    {
      id: 'compress',
      icon: 'rotate',
      label: strings.compressAction,
      title: strings.compressTitle,
      ariaLabel: strings.compressTitle,
      disabled: input.busy,
      run: input.onCompress,
    },
    {
      id: 'export',
      icon: 'export',
      label: strings.exportNotes,
      title: input.exportBlocked ? input.exportBlockedReason : strings.exportNotesAria,
      ariaLabel: input.exportBlocked ? input.exportBlockedReason : strings.exportNotesAria,
      tone: 'primary',
      disabled: input.busy || input.exportBlocked,
      run: input.onExport,
    },
  ];
}
