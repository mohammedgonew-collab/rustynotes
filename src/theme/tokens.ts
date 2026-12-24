/* ==========================================================================
   Token schema
   --------------------------------------------------------------------------
   Every value the interface paints with, in two families:

   COLOUR_TOKENS  semantic names, owned by a preset (src/theme/presets.ts).
                  A theme swaps meaning, not pixels: --surface-1 is "a panel",
                  whatever colour that happens to be in this preset.
   BASE_TOKENS    dimensions, shared by every preset: the type scale, the
                  spacing scale, radii, weights, tracking, layering. Names
                  spell their value (--sp-12 is 12px, --fs-13-5 is 13.5px),
                  so a theme author can retune the rhythm without guessing.
                  A preset may override any of them; none does today.

   The audit (`npm run theme:audit`) checks that every preset defines every
   colour token and that every text-on-background pair reaches 4.5:1. The
   settings schema and the theme registry both read these lists, so a new
   token shows up everywhere at once. Nothing outside this file and
   presets.ts is allowed to write a colour, a font or a spacing value.
   ========================================================================== */

/** What a token is for. Used by the audit's report and by the docs page. */
export type TokenKind =
  | 'colour'
  | 'font'
  | 'size'
  | 'space'
  | 'leading'
  | 'tracking'
  | 'radius'
  | 'weight'
  | 'stroke'
  | 'shadow'
  | 'motion'
  | 'layer'
  | 'metric';

/** CSS custom property for a token name: `surface-1` -> `--surface-1`. */
export function cssVar(name: string): string {
  return `--${name}`;
}

/**
 * Every colour token, with the one line that says what it paints.
 * A preset must define all of them; the audit fails if one is missing.
 */
export const COLOUR_TOKENS: Record<string, string> = {
  'bg-app': 'The window ground behind every panel.',
  'bg-stage': 'The area the page floats in; one step darker than the ground.',
  'page-paper': 'The sheet the PDF is drawn on. White in every preset: the document is not restyled.',
  'surface-1': 'Panels: sidebars, sheets, cards.',
  'surface-2': 'A raised block inside a panel.',
  'surface-3': 'A pressed or inset block inside a panel.',
  'surface-glass': 'Translucent panel over the page, for the bars that float.',
  'surface-hover': 'Hover fill for rows, chips and icon buttons.',
  'surface-sunken': 'Wells: inputs, rails, the notes composer.',
  'border-subtle': 'Everyday hairline between blocks.',
  'border-strong': 'Hairline that has to hold on its own: inputs, the palette shell.',
  'border-inset': 'The 1px inner highlight that gives a glass panel its edge.',
  'border-contrast': 'Ring drawn in ink over a colour swatch, so a pale dot still reads.',
  'text-primary': 'Body text, note text, headings.',
  'text-secondary': 'Supporting text that is still read.',
  'text-muted': 'Labels and captions that sit back.',
  'text-faint': 'The quietest text that is still real text: timestamps, counts, placeholders.',
  'text-on-accent': 'Text and icons on a filled accent surface.',
  'accent': 'The one interactive colour: focus, selection, the primary button.',
  'accent-hover': 'Accent under the pointer.',
  'accent-press': 'Accent held down.',
  'accent-soft': 'Accent wash for a selected row or a focus halo.',
  'accent-border': 'Accent hairline around a focused field.',
  'accent-glow': 'Accent shadow under the primary button and the marker rings.',
  'accent-contrast': 'Accent-tinted text that must stay readable on a panel.',
  'brand': 'The app mark: the book in the top bar. Defaults to the accent, but a preset may keep a brand colour of its own.',
  'brand-soft': 'The wash behind the app mark.',
  'brand-border': 'The hairline around the app mark.',
  'kind-note': 'Note marker fill and its rule in the notes column.',
  'kind-note-soft': 'Note wash behind a badge or a highlighted row.',
  'kind-note-border': 'Note hairline on badges and cards.',
  'kind-note-text': 'Note label text on a panel.',
  'kind-note-glow': 'Note ring around a selected marker on the page.',
  'kind-highlight': 'Highlight marker fill.',
  'kind-highlight-soft': 'Highlight wash.',
  'kind-highlight-border': 'Highlight hairline.',
  'kind-highlight-text': 'Highlight label text on a panel.',
  'kind-highlight-glow': 'Highlight ring around a selected marker.',
  'kind-question': 'Question marker fill.',
  'kind-question-soft': 'Question wash.',
  'kind-question-border': 'Question hairline.',
  'kind-question-text': 'Question label text on a panel.',
  'kind-question-glow': 'Question ring around a selected marker.',
  'danger': 'Destructive fill and icon.',
  'danger-soft': 'Destructive wash behind a warning row.',
  'danger-text': 'Destructive text on a panel.',
  'warn': 'Warning fill and icon.',
  'warn-soft': 'Warning wash.',
  'warn-text': 'Warning text on a panel.',
  'ok': 'Success fill and icon.',
  'ok-soft': 'Success wash.',
  'ok-text': 'Success text on a panel.',
  'folder-amber': 'Folder tab colour, amber.',
  'folder-teal': 'Folder tab colour, teal.',
  'folder-red': 'Folder tab colour, red.',
  'folder-blue': 'Folder tab colour, blue.',
  'folder-ink': 'Folder tab colour, neutral.',
  'shadow-page': 'The sheet lifted off the stage.',
  'shadow-panel': 'A panel floating over the app.',
  'shadow-pop': 'A menu or popover above everything.',
  'shadow-card': 'The smallest lift, for a card or a tab.',
  'shadow-marker': 'A note marker resting on the page.',
  'shadow-marker-hover': 'A marker under the pointer.',
  'shadow-marker-active': 'The marker that owns the open note.',
  'shadow-float': 'The floating text editor over the page.',
  'shadow-stage': 'The halo that lifts the page in reading mode.',
  'shadow-hair': 'A 1px dark ring used instead of a border where a border would shift layout.',
  'shadow-inset-hair': 'The same ring, inset, for swatches.',
  'shadow-chip': 'A thumbnail resting in the rail.',
  'shadow-swatch': 'A colour swatch in the pen palette.',
  'shadow-swatch-lift': 'The swatch being dragged or hovered.',
  'shadow-palette': 'The floating pen palette.',
  'shadow-palette-lift': 'The palette while dragged.',
  'scrim': 'The veil behind a sheet or dialog.',
  'scrim-strong': 'The heavier veil behind a full-window drop target.',
  'sheen': 'The faint top sheen on the reading stage.',
  'sheen-soft': 'A weaker sheen, for the drop zone gradient.',
  'sheen-strong': 'The strongest sheen, on the stage edge.',
  'sheen-none': 'The same sheen at zero, as a gradient stop.',
  'inset-highlight': 'The 1px light line along the top of a primary button.',
  'spectrum-ink': 'The ink-colour wheel in the pen palette.',
  'spectrum-hue': 'The hue strip in the text style bar.',
};

export type ColourToken = keyof typeof COLOUR_TOKENS;

/**
 * Colour tokens whose value is not a single colour: shadows are a whole
 * box-shadow, spectra are a whole gradient. They are still owned by the
 * preset, but the contrast audit cannot read them as a colour.
 */
export const COMPOSITE_TOKENS: string[] = Object.keys(COLOUR_TOKENS).filter(
  (name) => name.startsWith('shadow-') || name.startsWith('spectrum-'),
);

/** Colour tokens whose value must parse as one CSS colour. */
export const SOLID_COLOUR_TOKENS: string[] = Object.keys(COLOUR_TOKENS).filter(
  (name) => !COMPOSITE_TOKENS.includes(name),
);

/** Colour tokens grouped the way the audit and the docs present them. */
export const COLOUR_GROUPS: { title: string; tokens: string[] }[] = [
  { title: 'Ground', tokens: ['bg-app', 'bg-stage', 'page-paper'] },
  { title: 'Surfaces', tokens: ['surface-1', 'surface-2', 'surface-3', 'surface-glass', 'surface-hover', 'surface-sunken'] },
  { title: 'Lines', tokens: ['border-subtle', 'border-strong', 'border-inset', 'border-contrast'] },
  { title: 'Text', tokens: ['text-primary', 'text-secondary', 'text-muted', 'text-faint', 'text-on-accent'] },
  { title: 'Accent', tokens: ['accent', 'accent-hover', 'accent-press', 'accent-soft', 'accent-border', 'accent-glow', 'accent-contrast'] },
  { title: 'Brand', tokens: ['brand', 'brand-soft', 'brand-border'] },
  { title: 'Note kinds', tokens: ['kind-note', 'kind-note-soft', 'kind-note-border', 'kind-note-text', 'kind-note-glow', 'kind-highlight', 'kind-highlight-soft', 'kind-highlight-border', 'kind-highlight-text', 'kind-highlight-glow', 'kind-question', 'kind-question-soft', 'kind-question-border', 'kind-question-text', 'kind-question-glow'] },
  { title: 'Signals', tokens: ['danger', 'danger-soft', 'danger-text', 'warn', 'warn-soft', 'warn-text', 'ok', 'ok-soft', 'ok-text'] },
  { title: 'Folders', tokens: ['folder-amber', 'folder-teal', 'folder-red', 'folder-blue', 'folder-ink'] },
  { title: 'Depth', tokens: ['shadow-page', 'shadow-panel', 'shadow-pop', 'shadow-card', 'shadow-marker', 'shadow-marker-hover', 'shadow-marker-active', 'shadow-float', 'shadow-stage', 'shadow-hair', 'shadow-inset-hair', 'shadow-chip', 'shadow-swatch', 'shadow-swatch-lift', 'shadow-palette', 'shadow-palette-lift'] },
  { title: 'Veils', tokens: ['scrim', 'scrim-strong', 'sheen', 'sheen-soft', 'sheen-strong', 'sheen-none', 'inset-highlight'] },
  { title: 'Spectra', tokens: ['spectrum-ink', 'spectrum-hue'] },
];

/* The group list and the doc list must describe the same set, or a token
   would be invisible to the audit and to the settings previews. */
if (COLOUR_GROUPS.flatMap((group) => group.tokens).sort().join() !==
    Object.keys(COLOUR_TOKENS).sort().join()) {
  throw new Error('theme: COLOUR_GROUPS and COLOUR_TOKENS disagree');
}

/**
 * The shared dimension scale. Value-spelled on purpose: a theme author reads
 * `--sp-12` and knows it is 12px without opening anything.
 */
export const BASE_TOKENS = {
  /* Typefaces: bundled, never fetched. Arabic falls to IBM Plex Sans Arabic. */
  'font-ui': '\'Manrope Variable\', \'IBM Plex Sans Arabic\', system-ui, -apple-system, \'Segoe UI\', Tahoma, Arial, sans-serif',
  'font-mono': '\'Cascadia Mono\', \'Consolas\', \'SF Mono\', ui-monospace, monospace',
  'font-note': '\'Manrope Variable\', \'IBM Plex Sans Arabic\', \'Segoe UI\', Tahoma, Arial, sans-serif',
  'font-display': '\'Manrope Variable\', \'IBM Plex Sans Arabic\', system-ui, -apple-system, \'Segoe UI\', Tahoma, Arial, sans-serif',
  'font-ui-ar': '\'IBM Plex Sans Arabic\', \'Manrope Variable\', system-ui, \'Segoe UI\', Tahoma, Arial, sans-serif',
  'font-doc': 'Helvetica, Arial, sans-serif',
  'font-doc-serif': 'Georgia, \'Times New Roman\', serif',
  /* Font sizes, in px. */
  'fs-8': '8px',
  'fs-9': '9px',
  'fs-10': '10px',
  'fs-16': '16px',
  'fs-19': '19px',
  'fs-26': '26px',
  'fs-9-5': '9.5px',
  'fs-10-5': '10.5px',
  'fs-11-5': '11.5px',
  'fs-12-5': '12.5px',
  'fs-13-5': '13.5px',
  'fs-14-5': '14.5px',
  /* Leading. Unitless steps, plus the two fixed ones used on badges. */
  'lh-1': '1',
  'lh-1-2': '1.2',
  'lh-1-5': '1.5',
  'lh-1-6': '1.6',
  'lh-1-15': '1.15',
  'lh-1-22': '1.22',
  'lh-1-25': '1.25',
  'lh-1-45': '1.45',
  'lh-1-55': '1.55',
  'lh-1-62': '1.62',
  'lh-1-65': '1.65',
  'lh-1-72': '1.72',
  'lh-12px': '12px',
  'lh-15px': '15px',
  /* Tracking, in em. `n` marks a negative step. */
  'ls-0-01em': '0.01em',
  'ls-0-02em': '0.02em',
  'ls-0-03em': '0.03em',
  'ls-0-05em': '0.05em',
  'ls-0-06em': '0.06em',
  'ls-0-07em': '0.07em',
  'ls-0-08em': '0.08em',
  'ls-0-09em': '0.09em',
  'ls-0-16em': '0.16em',
  'ls-0-075em': '0.075em',
  'ls-n0-01em': '-0.01em',
  'ls-n0-025em': '-0.025em',
  /* Weights: the variable faces carry the half steps. */
  'fw-400': '400',
  'fw-500': '500',
  'fw-550': '550',
  'fw-600': '600',
  'fw-650': '650',
  'fw-700': '700',
  /* The spacing scale, in px. Every margin, padding and gap reads one. */
  'sp-1': '1px',
  'sp-2': '2px',
  'sp-3': '3px',
  'sp-4': '4px',
  'sp-5': '5px',
  'sp-6': '6px',
  'sp-7': '7px',
  'sp-8': '8px',
  'sp-9': '9px',
  'sp-10': '10px',
  'sp-11': '11px',
  'sp-12': '12px',
  'sp-14': '14px',
  'sp-16': '16px',
  'sp-20': '20px',
  'sp-24': '24px',
  'sp-28': '28px',
  'sp-32': '32px',
  'sp-44': '44px',
  'sp-48': '48px',
  'sp-52': '52px',
  'sp-70': '70px',
  /* Radii. `full` is a circle, `pill` is a stadium. */
  'r-2': '2px',
  'r-3': '3px',
  'r-4': '4px',
  'r-5': '5px',
  'r-6': '6px',
  'r-8': '8px',
  'r-9': '9px',
  'r-10': '10px',
  'r-12': '12px',
  'r-14': '14px',
  'r-16': '16px',
  'r-20': '20px',
  'r-full': '50%',
  'r-pill': '999px',
  /* Strokes: hairlines, focus rings, marker outlines. */
  'hairline': '1px',
  'stroke-2': '2px',
  'stroke-1-5': '1.5px',
  /* Motion. */
  'dur': '180ms',
  'dur-fast': '120ms',
  'dur-slow': '200ms',
  'ease-out': 'cubic-bezier(0.22, 0.72, 0.24, 1)',
  'ease-in-out': 'cubic-bezier(0.4, 0, 0.2, 1)',
  /* Layering. Numbered by z-index so the order is readable at a glance. */
  'z-1': '1',
  'z-2': '2',
  'z-5': '5',
  'z-6': '6',
  'z-8': '8',
  'z-9': '9',
  'z-12': '12',
  'z-15': '15',
  'z-20': '20',
  'z-25': '25',
  'z-30': '30',
  'z-40': '40',
  'z-41': '41',
  'z-45': '45',
  'z-60': '60',
  'z-65': '65',
  'z-70': '70',
  'z-80': '80',
  'z-900': '900',
  /* Metrics that the layout measures itself against. */
  'rail-w': '96px',
  'panel-w': '344px',
  'topbar-h': '45px',
  'statusbar-h': '30px',
} as const satisfies Record<string, string>;

export type BaseToken = keyof typeof BASE_TOKENS;

/** Every token, colour or dimension, as one list for docs and validation. */
export function allTokenNames(): string[] {
  return [...Object.keys(COLOUR_TOKENS), ...Object.keys(BASE_TOKENS)];
}

