/**
 * Run every sync lab scenario, or those whose name contains one of the
 * arguments, one after another, each in its own process.
 *
 *   pnpm test:sync-lab                 # all
 *   pnpm test:sync-lab member carry    # names containing "member" or "carry"
 */
import { spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { repoRoot } from '../app/helpers/preflight.js';

const dir = join(import.meta.dirname, 'scenarios');
const filters = process.argv.slice(2);
const names = readdirSync(dir)
  .filter((file) => file.endsWith('.ts'))
  .map((file) => file.slice(0, -3))
  .filter((name) => !filters.length || filters.some((f) => name.includes(f)))
  .sort();
if (!names.length) {
  console.error(`No scenario matches ${filters.join(', ')}`);
  process.exit(1);
}

const tsx = join(repoRoot, 'node_modules', '.bin', 'tsx');
// Each scenario's apps need a display; xvfb-run gives each its own.
const command = (file: string) =>
  process.env.DISPLAY ? [tsx, file] : ['xvfb-run', '-a', tsx, file];

function runOne(name: string) {
  const [bin, ...args] = command(join(dir, `${name}.ts`));
  const child = spawn(bin, args, {
    stdio: 'inherit',
    detached: true,
    env: { ...process.env, NODE_NO_WARNINGS: '1' }
  });
  const stop = () => {
    if (child.pid) process.kill(-child.pid, 'SIGTERM');
  };
  process.once('SIGINT', stop);
  process.once('SIGTERM', stop);
  return new Promise<number>((resolve) =>
    child.on('exit', (code, signal) => {
      process.off('SIGINT', stop);
      process.off('SIGTERM', stop);
      resolve(signal ? 1 : (code ?? 1));
    })
  );
}

const results: Array<{ name: string; pass: boolean; seconds: number }> = [];
let interrupted = false;
process.on('SIGINT', () => (interrupted = true));
for (const name of names) {
  if (interrupted) break;
  console.log(`\n=== ${name}`);
  const started = Date.now();
  const code = await runOne(name);
  results.push({
    name,
    pass: code === 0,
    seconds: Math.round((Date.now() - started) / 1000)
  });
}

const width = Math.max(...results.map((r) => r.name.length));
const minutes = (s: number) =>
  `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
console.log('\nScenario'.padEnd(width + 2), 'Result  Time');
for (const r of results) {
  console.log(
    r.name.padEnd(width),
    ' ',
    r.pass ? 'pass' : 'FAIL',
    '  ',
    minutes(r.seconds)
  );
}
const failed = results.filter((r) => !r.pass).length;
const total = results.reduce((sum, r) => sum + r.seconds, 0);
console.log(
  `\n${results.length - failed} passed, ${failed} failed in ${minutes(total)}`
);
process.exit(failed || interrupted ? 1 : 0);
