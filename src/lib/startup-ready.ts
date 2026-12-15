/**
 * Signals that the initial app shell has painted its first frame (the file
 * tree on desktop, or a fallback view such as onboarding, vault picker,
 * mobile, popout, or an error screen). Background work like service worker
 * registration and secondary layout chunks wait on this so they never compete
 * with the critical path to the first frame.
 */

let settled = false;
let resolveReady: (() => void) | undefined;
const ready = new Promise<void>((resolve) => {
  resolveReady = resolve;
});

export function markStartupShellReady(): void {
  if (settled) return;
  settled = true;
  resolveReady?.();
}

export function startupShellReady(fallbackMs = 10_000): Promise<void> {
  if (settled) return Promise.resolve();
  return new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, fallbackMs);
    void ready.then(() => {
      clearTimeout(timer);
      resolve();
    });
  });
}
