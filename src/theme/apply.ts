/* ==========================================================================
   Applying a preset
   --------------------------------------------------------------------------
   One function writes the whole look onto <html>: every token as a custom
   property, the preset id as `data-theme`, and the browser's own colour
   scheme so form controls and scrollbars follow. Nothing else in the app
   ever sets a colour, which is why switching a preset switches everything.

   The tokens are written inline rather than into a generated stylesheet so
   that the preset data in presets.ts stays the only definition: no build
   step, no generated file to forget, and a plugin that adds a preset at
   runtime gets exactly the same path as the five that ship.
   ========================================================================== */

import { cssVar } from './tokens';
import { getPreset, presetTokens } from './presets';
import type { ThemePreset } from './presets';

/** Names the last call wrote, so a preset swap can take back its own. */
let written: string[] = [];

export interface AppliedTheme {
  preset: ThemePreset;
  tokens: Record<string, string>;
}

/**
 * Write `preset` onto `root` (the document element by default).
 * Returns the preset and the full token set that was applied.
 */
export function applyTheme(
  id: string | null | undefined,
  root: HTMLElement = document.documentElement,
): AppliedTheme {
  const preset = getPreset(id);
  const tokens = presetTokens(preset);
  for (const name of written) {
    if (!(name in tokens)) root.style.removeProperty(cssVar(name));
  }
  for (const [name, value] of Object.entries(tokens)) {
    root.style.setProperty(cssVar(name), value);
  }
  written = Object.keys(tokens);
  root.dataset.theme = preset.id;
  root.style.colorScheme = preset.colorScheme;
  return { preset, tokens };
}

/** The token set a preset paints with, for previews and for the audit. */
export function themeTokens(id: string | null | undefined): Record<string, string> {
  return presetTokens(getPreset(id));
}

/**
 * The three colours a settings swatch shows for a preset: its ground, its
 * accent and its first note kind. Read from the same data the app paints
 * with, so a swatch can never drift from the theme it stands for.
 */
export function themeSwatch(id: string): {
  ground: string;
  surface: string;
  dots: [string, string, string];
} {
  const tokens = themeTokens(id);
  return {
    ground: tokens['bg-app'],
    surface: tokens['surface-2'],
    dots: [tokens['accent'], tokens['kind-note'], tokens['kind-highlight']],
  };
}
