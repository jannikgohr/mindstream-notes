/**
 * Starts the Linux desktop app under tauri-driver and WebKitWebDriver, and
 * hands back the slice of Playwright's Page that bench.mjs uses. WebKitGTK
 * has no DevTools protocol, so Playwright can't attach to it.
 *
 * WebKitWebDriver rejects native input (docs/internal/e2e/harness.md), so
 * clicks, typing and keys are DOM events dispatched from inside the page,
 * as the app e2e harness does. Locators find elements by role and name the
 * way Playwright does for the elements the bench touches: aria-label, else
 * the text, matched case-insensitively unless `exact`.
 */
import { spawn } from 'node:child_process';
import { readlinkSync, realpathSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { remote } from 'webdriverio';
import { exited, processTree, sleep } from '../measure.mjs';

const tauriDriver = join(homedir(), '.cargo', 'bin', 'tauri-driver');

// Runs in the page: resolves `steps` from the document and does `action` to
// the first match. Self-contained, since WebDriver sends it as source.
function act(steps, action, value) {
  const norm = (s) => s.replace(/\s+/g, ' ').trim();
  const roles = {
    button: 'button, [role="button"]',
    dialog: '[role="dialog"], dialog',
    alertdialog: '[role="alertdialog"]',
    complementary: 'aside, [role="complementary"]'
  };
  const nameOf = (e) => {
    const label = e.getAttribute('aria-label');
    if (label !== null) return norm(label);
    const by = e.getAttribute('aria-labelledby');
    if (by)
      return norm(
        by
          .split(' ')
          .map((id) => document.getElementById(id)?.textContent ?? '')
          .join(' ')
      );
    return norm(e.textContent ?? '');
  };
  const named = (e, { name, exact }) => {
    if (name === undefined) return true;
    const n = nameOf(e);
    if (typeof name === 'object')
      return new RegExp(name.source, name.flags).test(n);
    return exact
      ? n === norm(name)
      : n.toLowerCase().includes(norm(name).toLowerCase());
  };
  let found = [document];
  for (const step of steps) {
    if (step.first) {
      found = found.slice(0, 1);
      continue;
    }
    const selector = step.css ?? roles[step.role] ?? '[placeholder]';
    found = found
      .flatMap((root) => [...root.querySelectorAll(selector)])
      .filter((e) =>
        step.css
          ? true
          : e.checkVisibility() &&
            (step.role
              ? named(e, step)
              : e.placeholder.toLowerCase().includes(step.text.toLowerCase()))
      );
  }
  const e = found[0];
  if (!e || e === document) return { found: false };
  if (action === 'exists') return { found: true };
  if (action === 'attr') return { found: true, result: e.getAttribute(value) };
  if (action === 'text') return { found: true, result: e.innerText };
  if (!e.checkVisibility()) return { found: false };
  e.scrollIntoView({ block: 'center', inline: 'center' });
  e.focus?.();
  if (action === 'fill') {
    e.value = value;
    e.dispatchEvent(new InputEvent('input', { bubbles: true, data: value }));
    e.dispatchEvent(new Event('change', { bubbles: true }));
    return { found: true };
  }
  const rect = e.getBoundingClientRect();
  const at = {
    bubbles: true,
    cancelable: true,
    view: window,
    clientX: rect.left + rect.width / 2,
    clientY: rect.top + rect.height / 2,
    button: 0
  };
  e.dispatchEvent(new PointerEvent('pointerdown', { ...at, buttons: 1 }));
  e.dispatchEvent(new MouseEvent('mousedown', { ...at, buttons: 1 }));
  e.dispatchEvent(new PointerEvent('pointerup', at));
  e.dispatchEvent(new MouseEvent('mouseup', at));
  e.click();
  return { found: true };
}

class Locator {
  constructor(client, steps) {
    this.client = client;
    this.steps = steps;
  }
  #then(step) {
    return new Locator(this.client, [...this.steps, step]);
  }
  getByRole(role, { name, exact = false } = {}) {
    return this.#then({
      role,
      name:
        name instanceof RegExp
          ? { source: name.source, flags: name.flags }
          : name,
      exact
    });
  }
  getByPlaceholder(text) {
    return this.#then({ text });
  }
  locator(css) {
    return this.#then({ css });
  }
  first() {
    return this.#then({ first: true });
  }
  // Waits for a match, as Playwright's actions do.
  async #run(action, value, timeout = 30_000) {
    const end = performance.now() + timeout;
    for (;;) {
      const { found, result } = await this.client.execute(
        act,
        this.steps,
        action,
        value ?? null
      );
      if (found) return result;
      if (performance.now() > end)
        throw new Error(`no element for ${JSON.stringify(this.steps)}`);
      await sleep(50);
    }
  }
  click() {
    return this.#run('click');
  }
  fill(text) {
    return this.#run('fill', text);
  }
  waitFor({ timeout } = {}) {
    return this.#run('exists', null, timeout);
  }
  getAttribute(name) {
    return this.#run('attr', name);
  }
  innerText() {
    return this.#run('text');
  }
}

class Page extends Locator {
  constructor(client) {
    super(client, []);
    this.keyboard = {
      press: (key) =>
        client.execute((key) => {
          const target = document.activeElement ?? document.body;
          const init = { key, code: key, bubbles: true, cancelable: true };
          target.dispatchEvent(new KeyboardEvent('keydown', init));
          target.dispatchEvent(new KeyboardEvent('keyup', init));
        }, key)
    };
  }
  evaluate(fn, arg) {
    return this.client.execute(fn, arg ?? null);
  }
  // WebKitWebDriver streams no page events.
  on() {}
  // The outer size, which is the viewport under a window manager-less Xvfb.
  setViewportSize({ width, height }) {
    return this.client.setWindowSize(width, height);
  }
  screenshot({ path }) {
    return this.client.saveScreenshot(path);
  }
}

/**
 * Like measure.mjs's `launch`: resolves once the app's window has Tauri
 * loaded. `proc.pid` is the app's own process, below the two drivers, so
 * memory counts the app and the WebKit processes it starts. `t0` is taken
 * once the driver is listening, before it starts the app.
 */
export async function launchWebKitApp(exe, { env, port }) {
  const driver = spawn(
    tauriDriver,
    ['--port', String(port), '--native-port', String(port + 1)],
    {
      env: { ...process.env, LC_ALL: 'C.UTF-8', ...env },
      stdio: ['ignore', 'ignore', 'pipe']
    }
  );
  let stderr = '';
  driver.stderr.on('data', (chunk) => (stderr = (stderr + chunk).slice(-4000)));
  const stop = async () => {
    const pids = processTree(driver.pid);
    driver.kill('SIGTERM');
    await exited(driver, pids);
  };
  let client;
  try {
    const started = performance.now();
    while (
      !(await fetch(`http://127.0.0.1:${port}/status`).catch(() => null))?.ok
    ) {
      if (driver.exitCode !== null)
        throw new Error(
          `tauri-driver exited with ${driver.exitCode}: ${stderr}`
        );
      if (performance.now() - started > 30_000)
        throw new Error(`tauri-driver is not listening on ${port}: ${stderr}`);
      await sleep(50);
    }
    const t0 = performance.now();
    client = await remote({
      hostname: '127.0.0.1',
      port,
      logLevel: 'error',
      connectionRetryTimeout: 120_000,
      capabilities: { 'tauri:options': { application: exe } }
    });
    const page = new Page(client);
    while (!(await page.evaluate(() => !!window.__TAURI_INTERNALS__))) {
      if (performance.now() - t0 > 120_000)
        throw new Error(`${exe}: no window`);
      await sleep(50);
    }
    const target = realpathSync(exe);
    const pid = processTree(driver.pid).find((p) => {
      try {
        return readlinkSync(`/proc/${p}/exe`) === target;
      } catch {
        return false;
      }
    });
    if (!pid) throw new Error(`no ${target} process under tauri-driver`);
    return {
      proc: { pid },
      page,
      t0,
      async close() {
        // Like the window's close button: the app quits when its main
        // window closes and saves on the way out. Not awaited in the page,
        // which goes away before it could answer.
        await page
          .evaluate(() => {
            window.__TAURI_INTERNALS__.invoke('plugin:window|close', {
              label: 'main'
            });
          })
          .catch(() => {});
        await exited(driver, processTree(pid));
        await client.deleteSession().catch(() => {});
        await stop();
      }
    };
  } catch (error) {
    await client?.deleteSession().catch(() => {});
    await stop();
    throw error;
  }
}
