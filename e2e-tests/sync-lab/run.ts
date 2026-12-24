/**
 * Run every sync lab scenario, or those whose name contains one of the
 * arguments, one after another, each in its own process.
 *
 *   pnpm test:sync-lab                 # all
 *   pnpm test:sync-lab member carry    # names containing "member" or "carry"
 */
import { spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import net from 'node:net';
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

const SIGNALS = ['SIGINT', 'SIGTERM', 'SIGHUP'] as const;
const tsx = join(repoRoot, 'node_modules', '.bin', 'tsx');
// Each scenario's apps need a display; xvfb-run gives each its own.
const command = (file: string) =>
  process.env.DISPLAY ? [tsx, file] : ['xvfb-run', '-a', tsx, file];

function isFree(port: number) {
  return new Promise<boolean>((resolve) => {
    const server = net.createServer();
    server.once('error', () => resolve(false));
    server.listen(port, '127.0.0.1', () => server.close(() => resolve(true)));
  });
}

/**
 * The first port of a block that is free, for the devices of every scenario
 * (`startDevice`). The apps and drivers of a run that was killed outright
 * live on and keep theirs.
 */
async function freePortBase() {
  for (let base = 5300; base < 6300; base += 100) {
    const ports = Array.from({ length: 50 }, (_, i) => base + i);
    const free = await Promise.all(ports.map(isFree));
    if (free.every(Boolean)) return base;
    const taken = ports.filter((_, i) => !free[i]);
    console.warn(`Ports ${taken.join(', ')} are taken, by an earlier run?`);
  }
  throw new Error('no free ports for the devices from 5300 to 6300');
}

const portBase = process.env.SYNC_LAB_PORT_BASE ?? String(await freePortBase());

function runOne(name: string) {
  const [bin, ...args] = command(join(dir, `${name}.ts`));
  const child = spawn(bin, args, {
    stdio: 'inherit',
    detached: true,
    env: {
      ...process.env,
      NODE_NO_WARNINGS: '1',
      SYNC_LAB_PORT_BASE: portBase
    }
  });
  const stop = () => {
    if (child.pid) process.kill(-child.pid, 'SIGTERM');
  };
  for (const signal of SIGNALS) process.once(signal, stop);
  return new Promise<number>((resolve) =>
    child.on('exit', (code, signal) => {
      for (const signal of SIGNALS) process.off(signal, stop);
      resolve(signal ? 1 : (code ?? 1));
    })
  );
}

const results: Array<{ name: string; pass: boolean; seconds: number }> = [];
let interrupted = false;
for (const signal of SIGNALS) process.on(signal, () => (interrupted = true));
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
