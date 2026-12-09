import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import {
  newAccount,
  startDevice,
  stopAll,
  type Account,
  type Device
} from '../lab.js';
import { audit, type Expected } from './expect.js';
import { log, say, setLogFile } from './log.js';
import { describe } from './read.js';
import { signIn, step, steps } from './sync.js';

export interface Spec {
  /** Device name → account tag, in launch order. `null` starts signed out. */
  devices: Record<string, string | null>;
  /** Accounts with no device of their own, such as a member who never syncs. */
  accounts?: string[];
  /** After the audit, sign a new device into this account and audit it too.
   *  Its first sync's time and the database it leaves are logged. */
  fresh?: string;
  /** Device name → a database from 0.4 it starts on. */
  databases?: Record<string, string>;
  /** Tells apart the runs of a file that runs its scenario more than once. */
  variant?: string;
}

export interface Context {
  d: Record<string, Device>;
  devices: Device[];
  accounts: Record<string, Account>;
  /** Problems found along the way; the end-state audit adds its own. */
  problems: string[];
}

/** What a fresh device of `tag` should hold: what any device of it holds. */
function forFresh(
  expected: Expected,
  tagOf: Record<string, string | null>,
  tag: string
) {
  const keep = <T extends { seen?: string[]; at: string }>(items: T[]) =>
    items
      .filter((e) => !e.at.endsWith('[trashed]'))
      .filter((e) => !e.seen || e.seen.some((name) => tagOf[name] === tag))
      .map((e) => ({ ...e, seen: undefined }));
  return { notes: keep(expected.notes), folders: keep(expected.folders ?? []) };
}

/**
 * Run one scenario: make the accounts, start and sign in the devices (each
 * then offline with its sync timer off), run `body`, audit the end state and
 * exit non-zero with a readable report if anything is wrong.
 */
export async function scenario(
  spec: Spec,
  body: (ctx: Context) => Promise<Expected>
) {
  const file = basename(process.argv[1], '.ts');
  const name = spec.variant ? `${file} (${spec.variant})` : file;
  const runDir = mkdtempSync(join(tmpdir(), `sync-lab-${file}-`));
  setLogFile(join(runDir, 'scenario.log'));
  const started = Date.now();
  const problems: string[] = [];
  let report: string[] = [];
  let devices: Device[] = [];
  const describeAll = (list: Device[]) =>
    list.flatMap((device) => [`${device.name}:`, ...describe(device)]);
  try {
    const accounts: Record<string, Account> = {};
    const tags = [
      ...Object.values(spec.devices),
      ...(spec.accounts ?? []),
      spec.fresh
    ];
    for (const tag of tags) if (tag) accounts[tag] ??= await newAccount(tag);
    const d: Record<string, Device> = {};
    for (const [slot, [deviceName, tag]] of Object.entries(
      spec.devices
    ).entries()) {
      say(`starting ${deviceName}`);
      d[deviceName] = await startDevice(
        deviceName,
        slot,
        runDir,
        spec.databases?.[deviceName]
      );
      if (tag) await signIn(d[deviceName], accounts[tag]);
      else d[deviceName].offline();
    }
    devices = Object.values(d);
    const expected = await body({ d, devices, accounts, problems });
    say('checking the end state');
    problems.push(...(await audit(devices, expected)));
    report = describeAll(devices);

    if (spec.fresh) {
      await stopAll();
      say(`signing a fresh ${spec.fresh} device in`);
      const fresh = await startDevice('fresh', 3, runDir);
      devices = [fresh];
      await signIn(fresh, accounts[spec.fresh]);
      const syncStarted = Date.now();
      await step(fresh);
      const firstSync = {
        ms: Date.now() - syncStarted,
        versions: fresh.query<{ n: number }>(
          'SELECT count(*) AS n FROM note_versions'
        )[0].n,
        bytes: fresh.query<{ n: number }>(
          'SELECT page_count * page_size AS n FROM pragma_page_count(), pragma_page_size()'
        )[0].n
      };
      log('first sync', firstSync);
      say(
        `first sync took ${firstSync.ms} ms: ${firstSync.versions} note_versions rows, database ${(firstSync.bytes / 1048576).toFixed(2)} MB`
      );
      await steps([fresh], 2);
      problems.push(
        ...(await audit([fresh], forFresh(expected, spec.devices, spec.fresh)))
      );
      report.push(...describeAll([fresh]));
    }
  } catch (error) {
    problems.push(
      `scenario threw: ${(error as Error)?.stack ?? String(error)}`
    );
    try {
      report.push(...describeAll(devices.filter((device) => device.account)));
    } catch {
      // Nothing to show when a device never got a database.
    }
  } finally {
    await stopAll();
  }

  const seconds = Math.round((Date.now() - started) / 1000);
  log('result', { problems, seconds });
  if (problems.length === 0) {
    say(`PASS ${name} in ${seconds} s`);
    rmSync(runDir, { recursive: true, force: true });
    return;
  }
  console.log(`\nFAIL ${name} in ${seconds} s, ${problems.length} problems:`);
  for (const problem of problems) console.log(`- ${problem}`);
  if (report.length) console.log(`\nEnd state:\n${report.join('\n')}`);
  console.log(`\nLogs and profiles kept in ${runDir}`);
  process.exitCode = 1;
}
