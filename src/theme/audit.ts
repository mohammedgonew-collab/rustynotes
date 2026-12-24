/* ==========================================================================
   The contrast audit
   --------------------------------------------------------------------------
   Run with `npm run theme:audit`. It walks every preset in presets.ts,
   measures every pair in TEXT_PAIRS, prints a table, and exits non-zero if
   any pair is under its floor or if a preset is missing a colour token.
   ========================================================================== */

/* The audit runs under node, which the app's tsconfig does not describe;
   this is the whole of the node surface it uses. */
declare const process: { exit(code?: number): never; env: Record<string, string | undefined> };

import { COLOUR_TOKENS, SOLID_COLOUR_TOKENS } from './tokens';
import { PRESETS, presetTokens } from './presets';
import { auditTokens, contrastRatioLabel } from './contrast';
import { parseColour } from './contrast';

const problems: string[] = [];

for (const preset of PRESETS) {
  const missing = Object.keys(COLOUR_TOKENS).filter((name) => !(name in preset.colours));
  const unreadable = SOLID_COLOUR_TOKENS.filter((name) => !parseColour(preset.colours[name] ?? ''));
  if (missing.length) problems.push(`${preset.id}: missing colour tokens: ${missing.join(', ')}`);
  if (unreadable.length) problems.push(`${preset.id}: values that are not colours: ${unreadable.join(', ')}`);
}

/* `npm run theme:table` asks for the whole grid, not only the failures. */
const wantTable = Boolean(process.env.THEME_TABLE);
if (wantTable) console.log('preset\tscheme\tpair\tforeground\tbackground\tratio\tfloor\tresult');

const rows: string[] = [];
for (const preset of PRESETS) {
  const results = auditTokens(presetTokens(preset));
  const worst = results.reduce((acc, r) => Math.min(acc, r.ratio), Infinity);
  console.log(`\n${preset.label.en} (${preset.id}, ${preset.colorScheme}) — ${results.length} pairs, worst ${contrastRatioLabel(worst)}`);
  if (wantTable) {
    for (const result of results) {
      console.log(
        [preset.id, preset.colorScheme, result.what, result.fgValue, result.bgValue,
          contrastRatioLabel(result.ratio), `${result.min}:1`, result.pass ? 'pass' : 'FAIL'].join('\t'),
      );
    }
  }
  for (const result of results) {
    if (result.pass) continue;
    rows.push(`${preset.id}\t${result.what}\t${contrastRatioLabel(result.ratio)}\t${result.min}`);
    console.log(`  FAIL ${result.what.padEnd(46)} ${contrastRatioLabel(result.ratio)} (needs ${result.min})`);
  }
  const passed = results.filter((r) => r.pass).length;
  console.log(`  ${passed}/${results.length} pairs pass`);
}

if (rows.length) {
  problems.push(`${rows.length} text-on-background pairs are under their floor`);
}

if (problems.length) {
  console.error('\nFAILED');
  for (const problem of problems) console.error(` - ${problem}`);
  process.exit(1);
}
console.log('\nAll presets pass: every text-on-background pair is at or above its floor.');
