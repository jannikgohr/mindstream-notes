// @vitest-environment node
import { afterEach, expect, it, vi } from 'vitest';
import type { QueuedJobRow } from '$lib/api/plugin-jobs';

const PLUGIN = 'com.example.reader';

const api = vi.hoisted(() => ({
  claim: vi.fn(),
  check: vi.fn(),
  fail: vi.fn(async () => {}),
  finish: vi.fn(async () => {}),
  release: vi.fn(async () => {}),
  run: vi.fn(),
  settings: vi.fn(
    (): Record<string, unknown> => ({
      endpoint: 'http://a.test/v1'
    })
  )
}));

vi.mock('$lib/api/events', () => ({
  emit: async () => {},
  TauriEventName: {}
}));
vi.mock('$lib/api/plugin-jobs', () => ({
  pluginJobsClaim: api.claim,
  pluginJobsCheckRequest: api.check,
  pluginJobsFail: api.fail,
  pluginJobsFinish: api.finish,
  pluginJobsRelease: api.release,
  pluginJobsIsRunning: async () => true,
  pluginJobsRetryLater: async () => false
}));
vi.mock('./run-script', () => ({
  browserPluginSettings: api.settings,
  browserSettingValue: (_: string, key: string) =>
    key === 'api-key' ? 'sk-live-123' : undefined,
  runBrowserExport: async (...args: unknown[]) => ({
    output: await api.run(...args),
    effects: { jobs: [], texts: [] }
  })
}));

import { abortPluginJobs, runNextJob } from './jobs';
import { registerPlugin, resetPluginRegistry } from './registry.svelte';

const job: QueuedJobRow = {
  id: 7,
  pluginId: PLUGIN,
  dedupeKey: 'n:p',
  payload: '{}',
  prepare: 'prepare',
  continuation: 'done',
  noteId: 'n',
  pageId: 'p',
  attempts: 0
};

function reader() {
  registerPlugin(
    {
      manifestVersion: 2,
      id: PLUGIN,
      name: 'Reader',
      version: '1.0.0',
      runtime: 'wasm',
      entry: 'plugin.wasm',
      permissions: ['network.settingOrigin'],
      network: { destinations: [{ setting: 'endpoint' }] },
      contributes: {
        settings: [
          {
            sectionId: 'server',
            titleKey: 'server',
            settings: [
              { id: 'endpoint', labelKey: 'url', type: 'text', scope: 'D' },
              { id: 'api-key', labelKey: 'key', type: 'secret', scope: 'D' }
            ]
          }
        ]
      }
    },
    { granted: ['network.settingOrigin'] }
  );
}

const request = {
  method: 'POST',
  url: 'http://a.test/v1/chat/completions',
  headers: [{ header: 'authorization', fromSetting: 'api-key', prefix: '' }]
};

afterEach(() => {
  resetPluginRegistry();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

it('keeps a key the server echoes out of the job error', async () => {
  reader();
  api.claim.mockResolvedValue(job);
  api.check.mockResolvedValue({ request, context: null });
  const body = '{"error":{"message":"invalid key sk-live-123"}}';
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response(body, { status: 401 }))
  );
  api.run
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce(
      new Error('the server answered 401: invalid key sk-live-123')
    );

  await runNextJob(PLUGIN);

  const [, , input] = api.run.mock.calls[1] as [
    string,
    string,
    { response: { body: string } }
  ];
  expect(input.response.body).toBe(body);
  expect(api.fail).toHaveBeenCalledWith(
    7,
    'the server answered 401: invalid key [redacted]'
  );
});

it('sends nothing when the server URL changed while the request was checked', async () => {
  reader();
  api.claim.mockResolvedValue(job);
  api.check.mockImplementation(async () => {
    api.settings.mockReturnValue({ endpoint: 'http://b.test/v1' });
    return { request, context: null };
  });
  const fetch = vi.fn();
  vi.stubGlobal('fetch', fetch);

  await runNextJob(PLUGIN);

  expect(fetch).not.toHaveBeenCalled();
  expect(api.fail).toHaveBeenCalledWith(7, 'server URL changed');
});

it('returns a job claimed while Cancel all ran, without running it', async () => {
  reader();
  api.claim.mockImplementation(async () => {
    abortPluginJobs(PLUGIN);
    return job;
  });

  await runNextJob(PLUGIN);

  expect(api.run).not.toHaveBeenCalled();
  expect(api.release).toHaveBeenCalledWith(7);
});
