/* Compiles the theme module with the TypeScript that ships with the project
   (no bundler, no extra dependency), runs the audit, and passes its exit
   code through. `npm run theme:audit`. */
import { spawnSync } from 'node:child_process';
import { mkdtempSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const out = mkdtempSync(join(tmpdir(), 'rn-audit-'));
const tsc = join('node_modules', '.bin', 'tsc');
const compile = spawnSync(
  tsc,
  [
    'src/theme/audit.ts',
    '--outDir', out,
    '--module', 'commonjs',
    '--target', 'es2022',
    '--moduleResolution', 'bundler',
    '--skipLibCheck',
    '--esModuleInterop',
    '--ignoreConfig',
  ],
  { stdio: 'inherit' },
);
if (compile.status !== 0) process.exit(compile.status ?? 1);

const entry = join(out, 'audit.js');
if (!existsSync(entry)) {
  console.error('audit build produced no entry point');
  process.exit(1);
}
const run = spawnSync(process.execPath, [entry], { stdio: 'inherit' });
process.exit(run.status ?? 1);
