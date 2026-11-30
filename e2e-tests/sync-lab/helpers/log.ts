import { appendFileSync } from 'node:fs';

let logFile = '';

export function setLogFile(path: string) {
  logFile = path;
}

/** One JSON line in the scenario's log file. */
export function log(label: string, data: Record<string, unknown> = {}) {
  if (logFile)
    appendFileSync(logFile, `${JSON.stringify({ label, ...data })}\n`);
}

/** A progress line on the console, also kept in the log. */
export function say(message: string) {
  console.log(`[${new Date().toTimeString().slice(0, 8)}] ${message}`);
  log('say', { message });
}

export const pause = (ms: number) =>
  new Promise((resolve) => setTimeout(resolve, ms));
