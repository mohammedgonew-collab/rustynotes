/* ==========================================================================
   Settings, described rather than hard-coded
   --------------------------------------------------------------------------
   The settings screen is built from this description, not from markup. One
   list of sections, each with fields; the screen walks it and paints the
   right control per kind. That is what makes the screen extendable: a plugin
   (or a later slice of the app) contributes a field object, and the screen,
   the keyboard order and the labels all follow without touching the
   component.

   Two rules keep it honest:
     - a field carries its own current value and the way to change it, so the
       screen never reaches back into app state;
     - the theme field reads its options from the theme registry, so adding a
       preset to src/theme/presets.ts adds a card here with no edit to this
       file.
   ========================================================================== */

import { PRESETS, themeSwatch } from '../theme';
import type { ThemeId } from '../prefs';
import type { TabLoadMode } from '../tabLoad';
import type { UiLang, UiStrings } from '../i18n/translations';
import type { CloudState } from '../bridge';

export interface ThemeOption {
  id: string;
  label: string;
  blurb: string;
  ground: string;
  surface: string;
  dots: [string, string, string];
}

export interface SegmentedOption {
  value: string;
  label: string;
}

export interface ChoiceOption {
  value: string;
  label: string;
  hint: string;
}

export interface FieldAction {
  id: string;
  label: string;
  icon?: string;
  busy?: boolean;
  disabled?: boolean;
  run: () => void;
}

/** One control on the settings screen. */
export type SettingField =
  | {
      kind: 'theme';
      id: 'theme';
      label: string;
      hint: string;
      value: ThemeId;
      options: ThemeOption[];
      onChange: (next: string) => void;
    }
  | {
      kind: 'segmented';
      id: string;
      label: string;
      hint?: string;
      value: string;
      options: SegmentedOption[];
      onChange: (next: string) => void;
    }
  | {
      kind: 'toggle';
      id: string;
      label: string;
      hint?: string;
      value: boolean;
      onChange: (next: boolean) => void;
    }
  | {
      kind: 'choices';
      id: string;
      label: string;
      hint?: string;
      value: string;
      options: ChoiceOption[];
      onChange: (next: string) => void;
      /** A line under the choices, for the one caveat the choice carries. */
      note?: string;
    }
  | { kind: 'dots'; id: string; label: string; hint?: string; dots: string[] }
  | { kind: 'readout'; id: string; label: string; value: string; mono?: boolean }
  | { kind: 'path'; id: string; value: string }
  | { kind: 'text'; id: string; text: string; tone?: 'hint' | 'warn' | 'prose' }
  | { kind: 'actions'; id: string; actions: FieldAction[] }
  | {
      kind: 'removed';
      id: string;
      label: string;
      hint: string;
      empty: string;
      restoreLabel: string;
      rows: { path: string; name: string; where: string; gone: boolean }[];
      onRestore: (path: string) => void;
    }
  | { kind: 'keys'; id: string; rows: { keys: string[]; label: string }[] }
  | {
      /** A group of fields folded away behind one line, closed unless opened. */
      kind: 'advanced';
      id: string;
      label: string;
      hint?: string;
      fields: SettingField[];
    }
  | {
      kind: 'input';
      id: string;
      label: string;
      hint?: string;
      value: string;
      placeholder?: string;
      /** A link is written left to right, whatever the interface language is. */
      dir?: 'ltr';
      /** A value that is masked on screen and never read back out of the app. */
      secret?: boolean;
      busy?: boolean;
      onChange: (next: string) => void;
      /** Enter is the same as the one action this field is for. */
      onSubmit?: () => void;
    };

export interface SettingsSection {
  id: string;
  title: string;
  fields: SettingField[];
}

/** Everything the description needs from the app; no component internals. */
export interface SettingsContext {
  strings: UiStrings;
  lang: UiLang;
  theme: ThemeId;
  notesPanelSide: 'start' | 'end';
  favouritesOpen: boolean;
  tabLoad: TabLoadMode;
  version: string;
  libraryFolder: string | null;
  libraryState: {
    status: 'unset' | 'ok' | 'missing' | 'not_a_folder' | 'unreadable';
    imported: number;
    known: number;
    skipped: number;
    message: string | null;
  } | null;
  libraryBusy: boolean;
  /** Handouts hidden from the library, and which of them are gone from disk. */
  removedFiles: { path: string; display_name: string; folder?: string | null }[];
  missingPaths: string[];
  onRestoreFile: (path: string) => void;
  /** Back to the document. */
  onBack: () => void;
  onThemeChange: (theme: ThemeId) => void;
  onLangChange: (lang: UiLang) => void;
  onNotesPanelSide: (side: 'start' | 'end') => void;
  onFavouritesOpen: (open: boolean) => void;
  onTabLoad: (mode: TabLoadMode) => void;
  pictureMove: 'whole' | 'framed';
  onPictureMove: (mode: 'whole' | 'framed') => void;
  onPickFolder: () => void;
  onClearFolder: () => void;
  onRefreshFolder: () => void;
  /** The Drive folder the library reads from the cloud, or null while loading. */
  cloud: CloudState | null;
  cloudBusy: boolean;
  cloudError: string | null;
  /** The link he is typing, held by the app so the field survives a repaint. */
  driveLink: string;
  onDriveLinkChange: (value: string) => void;
  onDriveConnect: () => void;
  onDriveDisconnect: () => void;
  onDriveAuto: (on: boolean) => void;
  /** The key he is typing. It is never read back from the app. */
  driveKey: string;
  onDriveKeyChange: (value: string) => void;
  onDriveKeySave: () => void;
  onDriveKeyClear: () => void;
}

/** The theme cards, straight from the registry. */
export function themeOptions(lang: UiLang): ThemeOption[] {
  return PRESETS.map((preset) => {
    const swatch = themeSwatch(preset.id);
    return {
      id: preset.id,
      label: preset.label[lang],
      blurb: preset.blurb,
      ground: swatch.ground,
      surface: swatch.surface,
      dots: swatch.dots,
    };
  });
}

/** The whole settings screen, in order. */
export function buildSettings(ctx: SettingsContext): SettingsSection[] {
  const { strings, lang } = ctx;

  const shortcuts: { keys: string[]; label: string }[] = [
    { keys: ['1', '2', '3'], label: strings.shortcutSlots },
    { keys: ['Shift', '1', '2', '3'], label: strings.shortcutModes },
    { keys: ['V', 'P', 'T'], label: strings.shortcutTools },
    { keys: ['Ctrl', 'B'], label: strings.shortcutPanel },
    { keys: ['Ctrl', 'F'], label: strings.shortcutSearch },
    { keys: ['←', '→'], label: strings.shortcutPages },
    { keys: ['Ctrl', strings.keyWheel], label: strings.shortcutZoom },
    { keys: ['Del'], label: strings.shortcutDelete },
    { keys: ['Ctrl', 'Z'], label: strings.shortcutUndo },
    { keys: ['Ctrl', 'Shift', 'Z'], label: strings.shortcutRedo },
    { keys: ['Ctrl', 'Y'], label: strings.shortcutRedo },
    { keys: ['Esc'], label: strings.shortcutClose },
  ];

  const library: SettingField[] = [
    { kind: 'text', id: 'library-hint', text: strings.libraryHint, tone: 'hint' },
    { kind: 'path', id: 'library-path', value: ctx.libraryFolder ?? strings.libraryFolderNone },
  ];

  const state = ctx.libraryState;
  if (state && state.status !== 'unset' && state.status !== 'ok') {
    library.push({
      kind: 'text',
      id: 'library-status',
      tone: 'warn',
      text:
        state.status === 'missing'
          ? strings.libraryStatusMissing
          : state.status === 'not_a_folder'
            ? strings.libraryStatusNotFolder
            : strings.libraryStatusUnreadable,
    });
  }
  if (state && state.status === 'ok') {
    library.push({
      kind: 'readout',
      id: 'library-readout',
      label: '',
      mono: true,
      value: strings.libraryRefreshReadout(state.imported, state.known, state.skipped),
    });
  }

  const actions: FieldAction[] = [
    {
      id: 'library-pick',
      label: ctx.libraryFolder ? strings.libraryFolderChange : strings.libraryFolderChoose,
      icon: 'folder',
      disabled: ctx.libraryBusy,
      run: ctx.onPickFolder,
    },
    {
      id: 'library-refresh',
      label: ctx.libraryBusy ? strings.libraryRefreshing : strings.libraryRefresh,
      icon: ctx.libraryBusy ? 'spinner' : 'rotate',
      busy: ctx.libraryBusy,
      disabled: ctx.libraryBusy || !ctx.libraryFolder,
      run: ctx.onRefreshFolder,
    },
  ];
  if (ctx.libraryFolder) {
    actions.push({
      id: 'library-clear',
      label: strings.libraryFolderClear,
      disabled: ctx.libraryBusy,
      run: ctx.onClearFolder,
    });
  }
  library.push({ kind: 'actions', id: 'library-actions', actions });

  /* What he took out of the library, so nothing is lost inside the app. */
  library.push({
    kind: 'removed',
    id: 'library-removed',
    label: strings.removedTitle,
    hint: strings.removedBody,
    empty: strings.removedEmpty,
    restoreLabel: strings.removedRestore,
    rows: ctx.removedFiles.map((file) => {
      const gone = ctx.missingPaths.includes(file.path);
      return {
        path: file.path,
        name: file.display_name,
        where: gone ? strings.removedMissing : strings.removedReturnsTo(file.folder || strings.noFolder),
        gone,
      };
    }),
    onRestore: ctx.onRestoreFile,
  });

  /* The Drive folder: a link to paste, the two buttons that act on it, the one
     sentence about where the key comes from, and the switch that lets a folder
     keep its new files offline. */
  const linked = Boolean(ctx.cloud?.folder_id);
  const drive: SettingField[] = [
    { kind: 'text', id: 'drive-hint', text: strings.driveRowHint, tone: 'hint' },
    {
      kind: 'input',
      id: 'drive-link',
      label: strings.driveRow,
      value: ctx.driveLink,
      placeholder: 'https://drive.google.com/drive/folders/…',
      dir: 'ltr',
      busy: ctx.cloudBusy,
      onChange: ctx.onDriveLinkChange,
      onSubmit: ctx.onDriveConnect,
    },
    {
      kind: 'actions',
      id: 'drive-actions',
      actions: [
        {
          id: 'drive-connect',
          label: strings.driveConnect,
          icon: ctx.cloudBusy ? 'spinner' : 'cloud',
          busy: ctx.cloudBusy,
          disabled: ctx.cloudBusy || ctx.driveLink.trim().length === 0,
          run: ctx.onDriveConnect,
        },
        ...(linked
          ? [
              {
                id: 'drive-disconnect',
                label: strings.driveDisconnect,
                icon: 'close',
                disabled: ctx.cloudBusy,
                run: ctx.onDriveDisconnect,
              },
            ]
          : []),
      ],
    },
  ];
  if (linked && ctx.cloud?.folder_id) {
    /* The label and the id are separate fields: the id is left to right in both
       languages, and a sentence wrapping it would drag the Arabic around it. */
    drive.push({
      kind: 'text',
      id: 'drive-folder-label',
      text: strings.driveLinkedLabel,
      tone: 'hint',
    });
    drive.push({
      kind: 'path',
      id: 'drive-folder',
      value: strings.driveLinked(ctx.cloud.folder_id),
    });
  }
  if (ctx.cloudError) {
    drive.push({ kind: 'text', id: 'drive-error', text: ctx.cloudError, tone: 'warn' });
  }
  /* Whether a key is saved is useful to everyone, so that line stays out in the
     open. The key itself is a developer's errand: the field and its two buttons
     sit folded away, closed by default, inside this section. */
  drive.push({
    kind: 'text',
    id: 'drive-key-state',
    text: ctx.cloud?.key_set ? strings.driveKeySaved : strings.driveNoKey,
    tone: ctx.cloud?.key_set ? 'hint' : 'warn',
  });
  drive.push({
    kind: 'advanced',
    id: 'drive-advanced',
    label: strings.driveAdvanced,
    hint: strings.driveAdvancedHint,
    fields: [
      { kind: 'text', id: 'drive-key-note', text: strings.driveKeyNote, tone: 'hint' },
      {
        kind: 'input',
        id: 'drive-key',
        label: strings.driveKeyRow,
        hint: strings.driveKeyRowHint,
        value: ctx.driveKey,
        placeholder: 'paste your key',
        dir: 'ltr',
        secret: true,
        busy: ctx.cloudBusy,
        onChange: ctx.onDriveKeyChange,
        onSubmit: ctx.onDriveKeySave,
      },
      {
        kind: 'actions',
        id: 'drive-key-actions',
        actions: [
          {
            id: 'drive-key-save',
            label: strings.driveKeySave,
            icon: 'check',
            disabled: ctx.cloudBusy || ctx.driveKey.trim().length === 0,
            run: ctx.onDriveKeySave,
          },
          ...(ctx.cloud?.key_set
            ? [
                {
                  id: 'drive-key-clear',
                  label: strings.driveKeyClear,
                  icon: 'trash',
                  disabled: ctx.cloudBusy,
                  run: ctx.onDriveKeyClear,
                },
              ]
            : []),
        ],
      },
    ],
  });
  drive.push({
    kind: 'toggle',
    id: 'drive-auto',
    label: strings.driveAutoRow,
    hint: linked ? strings.driveAutoHint : strings.driveAutoNeedsFolder,
    value: Boolean(ctx.cloud?.auto_download),
    onChange: ctx.onDriveAuto,
  });

  return [
    {
      id: 'appearance',
      title: strings.secAppearance,
      fields: [
        {
          kind: 'theme',
          id: 'theme',
          label: strings.themeRow,
          hint: strings.themeRowHint,
          value: ctx.theme,
          options: themeOptions(lang),
          onChange: ctx.onThemeChange,
        },
        {
          kind: 'segmented',
          id: 'language',
          label: strings.languageRow,
          hint: strings.languageHint,
          value: ctx.lang,
          options: [
            { value: 'en', label: 'EN' },
            { value: 'ar', label: 'عربي' },
          ],
          onChange: (next) => ctx.onLangChange(next === 'ar' ? 'ar' : 'en'),
        },
      ],
    },
    { id: 'library', title: strings.secLibrary, fields: library },
    { id: 'drive', title: strings.secDrive, fields: drive },
    {
      id: 'notes',
      title: strings.secNotes,
      fields: [
        {
          kind: 'segmented',
          id: 'notes-side',
          label: strings.notesSideRow,
          hint: strings.notesSideRowHint,
          value: ctx.notesPanelSide,
          options: [
            { value: 'start', label: strings.sideStart },
            { value: 'end', label: strings.sideEnd },
          ],
          onChange: (next) => ctx.onNotesPanelSide(next === 'start' ? 'start' : 'end'),
        },
        {
          kind: 'toggle',
          id: 'favourites',
          label: strings.favouritesRow,
          hint: strings.favouritesRowHint,
          value: ctx.favouritesOpen,
          onChange: ctx.onFavouritesOpen,
        },
        {
          kind: 'dots',
          id: 'note-colours',
          label: strings.noteColoursRow,
          hint: strings.noteColoursHint,
          dots: ['dot--note', 'dot--highlight', 'dot--question'],
        },
      ],
    },
    {
      id: 'performance',
      title: strings.secPerformance,
      fields: [
        {
          kind: 'choices',
          id: 'tab-load',
          label: strings.tabLoadRow,
          value: ctx.tabLoad,
          options: [
            { value: 'light', label: strings.tabLoadLight, hint: strings.tabLoadLightHint },
            { value: 'instant', label: strings.tabLoadInstant, hint: strings.tabLoadInstantHint },
          ],
          onChange: (next) => ctx.onTabLoad(next === 'instant' ? 'instant' : 'light'),
          note: strings.tabLoadFallbackNote,
        },
        {
          kind: 'choices',
          id: 'picture-move',
          label: strings.pictureMoveRow,
          value: ctx.pictureMove,
          options: [
            { value: 'whole', label: strings.pictureMoveWhole, hint: strings.pictureMoveWholeHint },
            { value: 'framed', label: strings.pictureMoveFramed, hint: strings.pictureMoveFramedHint },
          ],
          onChange: (next) => ctx.onPictureMove(next === 'framed' ? 'framed' : 'whole'),
        },
      ],
    },
    {
      id: 'keys',
      title: strings.secKeyboard,
      fields: [{ kind: 'keys', id: 'keys', rows: shortcuts }],
    },
    {
      id: 'about',
      title: strings.secAbout,
      fields: [
        { kind: 'text', id: 'about-body', text: strings.aboutBody, tone: 'prose' },
        {
          kind: 'readout',
          id: 'version',
          label: strings.aboutRow,
          mono: true,
          value: `${strings.versionLabel} ${ctx.version}`,
        },
      ],
    },
  ];
}
