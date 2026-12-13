import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve, sep } from 'node:path';
import {
  CALLOUTS_SOURCE,
  importAndOpenCallouts,
  savedBody,
  typeAtEnd,
  waitForQuotes
} from '../../helpers/callouts.js';
import {
  clickElement,
  clickName,
  closeSettingsDialog,
  restartApp,
  setPluginEnabledByName,
  treeItem,
  waitForShell
} from '../../helpers/harness.js';
import { repoRoot } from '../../helpers/preflight.js';

const id = 'com.example.wasm-lifecycle';

async function invoke<T>(
  command: string,
  args: Record<string, unknown> = {}
): Promise<T> {
  return browser.execute(
    async (command, args) => {
      const api = (
        window as unknown as {
          __TAURI_INTERNALS__: {
            invoke(
              command: string,
              args: Record<string, unknown>
            ): Promise<unknown>;
          };
        }
      ).__TAURI_INTERNALS__;
      return api.invoke(command, args);
    },
    command,
    args
  ) as Promise<T>;
}

/**
 * The conformance component. CI builds it next to the app binary. Elsewhere
 * it is built from source here, which needs the wasm32-unknown-unknown target.
 */
function conformanceComponent(work: string): string {
  const prebuilt = process.env.MINDSTREAM_E2E_PLUGIN_COMPONENT;
  if (prebuilt) return resolve(repoRoot, prebuilt);
  execFileSync(process.execPath, [
    join(repoRoot, 'plugin-sdk/fixtures.mjs'),
    '--out',
    work,
    'conformance-rust'
  ]);
  return join(work, 'conformance-rust.wasm');
}

function signPackage(work: string, folder: string): void {
  execFileSync(process.execPath, [
    join(repoRoot, 'src-tauri/scripts/sign-plugin.mjs'),
    folder,
    '--generate',
    join(work, 'test-key.pem')
  ]);
}

interface ProbeState {
  beats: number;
  result: string | null;
}

async function startRunaway(): Promise<void> {
  await browser.execute((id) => {
    const target = window as unknown as {
      __wasmLifecycle: ProbeState;
      __TAURI_INTERNALS__: {
        invoke(
          command: string,
          args: Record<string, unknown>
        ): Promise<unknown>;
      };
    };
    const state: ProbeState = { beats: 0, result: null };
    target.__wasmLifecycle = state;
    const frame = () => {
      state.beats += 1;
      if (state.result === null) requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
    void target.__TAURI_INTERNALS__
      .invoke('plugins_run_script', {
        id,
        export: 'spin',
        input: {}
      })
      .then(
        () => {
          state.result = 'unexpected success';
        },
        (error: unknown) => {
          state.result = JSON.stringify(error);
        }
      );
  }, id);
  await browser.waitUntil(async () => (await probeState()).beats >= 2, {
    timeout: 1000,
    interval: 10,
    timeoutMsg: 'WebView frames stopped during a runaway plugin'
  });
}

async function probeState(): Promise<ProbeState> {
  return browser.execute(
    () =>
      (
        window as unknown as {
          __wasmLifecycle: ProbeState;
        }
      ).__wasmLifecycle
  );
}

async function expectCancellation(): Promise<void> {
  await browser.waitUntil(async () => (await probeState()).result !== null, {
    timeout: 2000,
    interval: 10,
    timeoutMsg: 'plugin cancellation did not settle'
  });
  assert.match((await probeState()).result ?? '', /cancel/i);
}

describe('signed Wasm plugin lifecycle in the packaged app', function () {
  let work: string;

  before(async () => {
    await waitForShell();
    work = mkdtempSync(join(tmpdir(), 'mindstream-wasm-lifecycle-'));
    const folder = join(work, 'package');
    mkdirSync(folder);
    const sharedFixture = process.env.MINDSTREAM_E2E_PLUGIN_FIXTURE;
    if (sharedFixture) {
      // Reuse an already signed package for the desktop/Android comparison.
      for (const file of ['manifest.json', 'plugin.wasm', 'signature.json']) {
        copyFileSync(join(sharedFixture, file), join(folder, file));
      }
    } else {
      copyFileSync(conformanceComponent(work), join(folder, 'plugin.wasm'));
      writeFileSync(
        join(folder, 'manifest.json'),
        JSON.stringify({
          manifestVersion: 2,
          id,
          name: 'Wasm lifecycle probe',
          version: '1.0.0',
          runtime: 'wasm',
          entry: 'plugin.wasm',
          permissions: [
            'notes.read',
            'pluginStorage.read',
            'pluginStorage.write'
          ],
          contributes: {}
        })
      );
      signPackage(work, folder);
    }
    assert.equal(await invoke('plugins_install', { sourcePath: folder }), id);
    await invoke('plugins_discover');
  });

  after(async () => {
    await invoke('plugins_remove', { id }).catch(() => {});
    if (work) {
      assert.ok(resolve(work).startsWith(resolve(tmpdir()) + sep));
      assert.ok(work.includes('mindstream-wasm-lifecycle-'));
      rmSync(work, { recursive: true, force: true });
    }
  });

  it('gates approval, reaches storage, and cancels disable/remove without blocking frames or another plugin', async () => {
    await assert.rejects(
      invoke('plugins_run_script', { id, export: 'echo', input: {} })
    );
    await invoke('plugins_approve', { id });
    await invoke('plugins_enable', { id });
    const report = await invoke<{ storage: Record<string, unknown> }>(
      'plugins_run_script',
      {
        id,
        export: 'report',
        input: {}
      }
    );
    assert.deepEqual(report.storage.write, { ok: null });
    assert.deepEqual(report.storage.readAfter, { ok: '{"n":1}' });
    assert.deepEqual(report.storage.readDeleted, { ok: null });

    // Compile the unrelated plugin before starting the one-second runaway.
    await invoke('plugins_run_script', {
      id: 'com.mindstream.templates.core',
      export: 'renderTemplate',
      input: { title: 'Warmup', body: '' }
    });
    await startRunaway();
    assert.deepEqual(
      await invoke('plugins_run_script', {
        id: 'com.mindstream.templates.core',
        export: 'renderTemplate',
        input: { title: 'Still responsive', body: 'Other plugin completed' }
      }),
      { title: 'Still responsive', body: 'Other plugin completed' }
    );
    assert.equal(
      (await probeState()).result,
      null,
      'runaway must still be active before disable'
    );
    await invoke('plugins_disable', { id });
    await expectCancellation();
    await invoke('plugins_enable', { id });
    const recovered = await invoke<{ recovered: boolean }>(
      'plugins_run_script',
      {
        id,
        export: 'echo',
        input: { recovered: true }
      }
    );
    assert.equal(recovered.recovered, true);

    await startRunaway();
    await invoke('plugins_remove', { id });
    await expectCancellation();
    // Removal deletes the device package but keeps the vault's approval
    // record, disabled, so a reinstall cannot silently inherit it.
    const removed = await invoke<{ enabled: boolean } | null>('plugins_get', {
      id
    });
    assert.equal(removed?.enabled, false);
    await assert.rejects(
      invoke('plugins_run_script', { id, export: 'echo', input: {} })
    );
  });
});

describe('a markdown plugin toggled with its note open', function () {
  async function setCallouts(enabled: boolean): Promise<void> {
    await clickName('Open settings');
    await clickName('Plugins');
    await setPluginEnabledByName('Callouts', enabled);
    await closeSettingsDialog(browser);
  }

  it('drops and restores callouts live, and after a restart', async () => {
    await waitForShell();
    const id = await importAndOpenCallouts();
    const callouts = ['note', 'tip', 'warning'];
    await waitForQuotes(callouts, 'no callouts rendered');

    await setCallouts(false);
    await waitForQuotes(
      [null, null, null],
      'the open note kept its callouts with the plugin off'
    );
    // Without the plugin the markers are plain text, and saving must not
    // escape them.
    await typeAtEnd(' EDIT-TWO');
    const saved = await savedBody(id, 'EDIT-TWO');
    assert.equal(
      saved.trimEnd(),
      CALLOUTS_SOURCE.trimEnd().replace(
        'Plain paragraph.',
        'Plain paragraph. EDIT-TWO'
      )
    );

    await setCallouts(true);
    await waitForQuotes(callouts, 'the callouts did not come back live');

    await restartApp();
    await waitForShell();
    await waitForQuotes(callouts, 'the restored note shows no callouts');
  });
});

// The frame's own report, returned as diagnostics so the app lists them.
const WEBVIEW_PREVIEW = `
export async function render(input, { root }) {
  const blocked = new Promise((resolve) =>
    addEventListener('securitypolicyviolation', (e) => resolve(e.violatedDirective), { once: true })
  );
  fetch('https://example.invalid/').catch(() => {});
  let top = 'blocked';
  try { top = parent.parent.document.title; } catch {}
  return {
    preview: { mime: 'text/html', text: '<p>' + input.body + '</p>' },
    diagnostics: [
      'webview ran: ' + input.body,
      'root: ' + (root instanceof HTMLElement),
      'ipc: ' + typeof window.__TAURI_INTERNALS__ + '/' + typeof window.ipc,
      'origin: ' + self.origin,
      'app document: ' + top,
      'fetch: ' + (await blocked),
      'webrtc: ' + typeof RTCPeerConnection
    ].map((message) => ({ message, severity: 'info' }))
  };
}
`;

describe('a webview preview in the packaged app', function () {
  const id = 'com.example.webview-preview';
  let work: string;

  before(async () => {
    await waitForShell();
    work = mkdtempSync(join(tmpdir(), 'mindstream-webview-preview-'));
    const folder = join(work, 'package');
    mkdirSync(folder);
    copyFileSync(conformanceComponent(work), join(folder, 'plugin.wasm'));
    writeFileSync(join(folder, 'preview.mjs'), WEBVIEW_PREVIEW);
    writeFileSync(
      join(folder, 'manifest.json'),
      JSON.stringify({
        manifestVersion: 2,
        id,
        name: 'Webview preview probe',
        version: '1.0.0',
        runtime: 'wasm',
        entry: 'plugin.wasm',
        permissions: [],
        contributes: {
          noteKinds: [
            {
              id: 'probe',
              labelKey: 'kind.probe',
              render: { export: 'echo', webview: { entry: 'preview.mjs' } }
            }
          ]
        }
      })
    );
    signPackage(work, folder);
    assert.equal(await invoke('plugins_install', { sourcePath: folder }), id);
    await invoke('plugins_approve', { id });
    await invoke('plugins_enable', { id });
    await invoke('plugins_discover');
  });

  after(async () => {
    await invoke('plugins_remove', { id }).catch(() => {});
    if (work) {
      assert.ok(resolve(work).startsWith(resolve(tmpdir()) + sep));
      assert.ok(work.includes('mindstream-webview-preview-'));
      rmSync(work, { recursive: true, force: true });
    }
  });

  it('runs under its own policy, cut off from the app and the network', async () => {
    await invoke('create_note', {
      input: {
        title: 'Webview probe',
        body: 'hello-webview',
        parent_collection_id: null,
        note_kind: `plugin.${id}.probe`
      }
    });
    // The tree and the plugin registry load at startup.
    await browser.refresh();
    await waitForShell();
    await clickElement(treeItem('Webview probe'));
    let report: string[] = [];
    await browser
      .waitUntil(
        async () => {
          report = await browser.execute(() =>
            Array.from(document.querySelectorAll('li')).map(
              (li) => li.textContent?.trim() ?? ''
            )
          );
          return report.some((line) => line.startsWith('fetch: '));
        },
        { timeout: 30_000 }
      )
      .catch(() => {
        throw new Error(
          `the webview preview never reported back: ${JSON.stringify(report)}`
        );
      });
    await browser.switchToFrame(await $('iframe[title="Plugin note preview"]'));
    await browser.switchToFrame(0);
    const shown = await browser.execute(
      () => document.getElementById('plugin-preview-root')?.textContent ?? ''
    );
    await browser.switchToParentFrame();
    await browser.switchToParentFrame();
    assert.equal(shown, 'hello-webview');
    for (const line of [
      'webview ran: hello-webview',
      'root: true',
      'ipc: undefined/undefined',
      'origin: null',
      'app document: blocked',
      'fetch: connect-src',
      'webrtc: undefined'
    ]) {
      assert.ok(
        report.includes(line),
        `${line} not in ${JSON.stringify(report)}`
      );
    }
  });
});
