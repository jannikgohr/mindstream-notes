// @vitest-environment node
// Mirrors the request tests in src-tauri/src/plugins/jobs/tests.rs.
import { createServer, type IncomingMessage } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { listen, TauriEventName } from '$lib/api/events';
import type { JobRequest } from '$lib/api/plugin-jobs';
import { applyEffects, fillHeaders, retryableStatus, send } from './jobs';

const noteDataWrite = vi.hoisted(() => vi.fn(async () => 'written'));
vi.mock('$lib/api/plugin-note-data', () => ({ noteDataWrite }));

interface Received {
  method?: string;
  url?: string;
  headers: IncomingMessage['headers'];
  body: string;
}

const servers: ReturnType<typeof createServer>[] = [];
afterEach(() => {
  for (const server of servers.splice(0)) server.close();
});

/** Answers every request with `status`, `headers` and `body`. */
async function mockServer(
  status: number,
  body: string,
  headers: Record<string, string> = {}
) {
  const received: Received[] = [];
  const server = createServer((req, res) => {
    let data = '';
    req.on('data', (chunk) => (data += chunk));
    req.on('end', () => {
      received.push({
        method: req.method,
        url: req.url,
        headers: req.headers,
        body: data
      });
      res.writeHead(status, { 'content-type': 'application/json', ...headers });
      res.end(body);
    });
  });
  servers.push(server);
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address() as AddressInfo;
  return { url: `http://127.0.0.1:${port}`, received };
}

const post = (url: string, extra: Partial<JobRequest> = {}): JobRequest => ({
  method: 'POST',
  url,
  headers: [],
  body: '{}',
  ...extra
});

describe('send', () => {
  it('sends the body and filled headers and returns the response', async () => {
    const server = await mockServer(200, '{"ok":true}');
    const request = post(`${server.url}/v1/chat/completions`, {
      contentType: 'application/json',
      headers: [
        { header: 'authorization', fromSetting: 'apiKey', prefix: 'Bearer ' }
      ]
    });
    const headers = fillHeaders(request, (key) =>
      key === 'apiKey' ? 'sk-test' : undefined
    );
    const result = await send(request, headers, new AbortController().signal);
    expect(result).toMatchObject({
      response: { status: 200, body: '{"ok":true}' }
    });
    expect(server.received[0]).toMatchObject({
      method: 'POST',
      url: '/v1/chat/completions',
      body: '{}'
    });
    expect(server.received[0].headers.authorization).toBe('Bearer sk-test');
    expect(server.received[0].headers.cookie).toBeUndefined();
  });

  it('refuses an oversized response', async () => {
    const server = await mockServer(200, 'x'.repeat(1024 * 1024 + 1));
    const result = await send(
      post(`${server.url}/x`),
      [],
      new AbortController().signal
    );
    expect(result).toMatchObject({ error: { kind: 'size' } });
  });

  it('reports an unreachable server as a transport error', async () => {
    const server = await mockServer(200, '');
    servers.pop()!.close();
    const result = await send(
      post(`${server.url}/x`),
      [],
      new AbortController().signal
    );
    expect(result).toMatchObject({ error: { kind: 'transport' } });
  });

  it('keeps a malformed key out of the error', async () => {
    const send_ = send(
      post('http://127.0.0.1:9/x'),
      [['authorization', 'Bearer sk-live-123\nx-other: 1']],
      new AbortController().signal
    );
    await expect(send_).rejects.toThrow('not valid');
    await expect(send_).rejects.not.toThrow('sk-live-123');
  });

  it('stops when aborted', async () => {
    const server = await mockServer(200, '{}');
    const controller = new AbortController();
    controller.abort();
    expect(await send(post(`${server.url}/x`), [], controller.signal)).toEqual({
      aborted: true
    });
  });
});

it('leaves out headers whose setting is not set', () => {
  const request = post('http://h/x', {
    headers: [{ header: 'authorization', fromSetting: 'apiKey', prefix: 'B ' }]
  });
  expect(fillHeaders(request, () => undefined)).toEqual([]);
  expect(fillHeaders(request, () => '')).toEqual([]);
  expect(fillHeaders(request, () => 'k')).toEqual([['authorization', 'B k']]);
});

it('retries server errors, timeouts and rate limits', () => {
  for (const status of [500, 503, 408, 429])
    expect(retryableStatus(status)).toBe(true);
  for (const status of [200, 400, 401, 404, 413])
    expect(retryableStatus(status)).toBe(false);
});

it('stores note data once per note, in the order the call set it', async () => {
  const fit = await applyEffects('com.example.p', {
    jobs: [],
    texts: [],
    noteData: [
      { noteId: 'n1', key: 'a', value: '1' },
      { noteId: 'n2', key: 'b', value: null },
      { noteId: 'n1', key: 'a', value: '2' }
    ]
  });
  expect(fit).toBe(true);
  expect(noteDataWrite.mock.calls).toEqual([
    [
      'com.example.p',
      'n1',
      [
        ['a', '1'],
        ['a', '2']
      ]
    ],
    ['com.example.p', 'n2', [['b', null]]]
  ]);
});

it('tells of the note data stored before a later write failed', async () => {
  const told: string[][] = [];
  const stop = await listen(TauriEventName.NoteDataChanged, (ids) => {
    told.push(ids);
  });
  noteDataWrite
    .mockResolvedValueOnce('written')
    .mockRejectedValueOnce(new Error('disk full'));
  await expect(
    applyEffects('com.example.p', {
      jobs: [],
      texts: [],
      noteData: [
        { noteId: 'n1', key: 'a', value: '1' },
        { noteId: 'n2', key: 'a', value: '1' }
      ]
    })
  ).rejects.toThrow('disk full');
  stop();
  expect(told).toEqual([['n1']]);
});
