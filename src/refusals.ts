import type { UiStrings } from './i18n/translations';

/**
 * The sentence a refusal is shown as.
 *
 * The engine's own message is for us: it carries the numbers that justify the refusal
 * and a code in brackets. None of that means anything to the person editing, and this
 * app is read in Arabic as often as in English, so every refusal becomes one plain
 * sentence in the reader's language. A refusal we do not recognise still says that the
 * file was not changed, because that is the thing the reader needs to know.
 */
export function refusalText(reason: unknown, strings: UiStrings): string {
  const raw = String(reason ?? '');
  const code = /\[([a-z_]+)\]/.exec(raw)?.[1] ?? '';
  switch (code) {
    case 'no_room':
      return strings.refusalNoRoom;
    case 'empty_text':
      return strings.refusalEmpty;
    case 'unsupported_layout':
      return strings.refusalUnsupported;
    case 'multi_run':
      return strings.refusalMultiRun;
    case 'alignment':
      return strings.refusalAlignment;
    case 'unnamed_glyph':
    case 'no_printable_chars':
      return strings.refusalUnnamed;
    default:
      return strings.refusalGeneric;
  }
}
