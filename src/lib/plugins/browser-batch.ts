/**
 * `mindstream:plugin/batch` for builds without the Rust backend. Each command
 * runs through the same scalar import a plugin would call, so permissions,
 * paths and per-operation limits are the scalar ones. Validation, result
 * accounting and failure records follow `src-tauri/plugin-runtime/src/wasm/batch.rs`.
 */

export const MAX_COMMANDS = 128;
export const MAX_TEXT_INPUTS = 1024;
export const MAX_INPUT_BYTES = 1024 * 1024;
export const MAX_RESULT_BYTES = 8 * 1024 * 1024;

type TextInput =
  | { tag: 'literal'; val: string }
  | { tag: 'previous'; val: number };

/** `batch.operation`, as jco lifts it. */
export type BatchOperation =
  | { tag: 'log'; val: { level: string; message: TextInput } }
  | { tag: 'uuid' | 'now-millis' | 'now' | 'notes-all' }
  | { tag: 'random-bytes'; val: number }
  | {
      tag:
        | 'has-permission'
        | 'frontmatter'
        | 'notes-get'
        | 'storage-read'
        | 'storage-list'
        | 'storage-delete'
        | 'tool-available';
      val: TextInput;
    }
  | {
      tag: 'clock-format';
      val: { timestamp: TextInput; pattern: TextInput; locale?: TextInput };
    }
  | {
      tag: 'clock-add';
      val: { timestamp: TextInput; amount: bigint; unit: string };
    }
  | { tag: 'storage-write'; val: { path: TextInput; contents: TextInput } }
  | {
      tag: 'tool-run';
      val: {
        toolId: TextInput;
        args: TextInput[];
        stdin?: TextInput;
        timeoutMs?: number;
        outputBase64: boolean;
      };
    };

export interface BatchCommand {
  operation: BatchOperation;
  keep: boolean;
}

interface NoteMeta {
  id: string;
  title: string;
  tags: string[];
  kind: string;
  folderId?: string;
  folderPath: string;
  created: string;
  modified: string;
}

/** `batch.value`, as jco lowers it. */
export type BatchValue =
  | { tag: 'none' }
  | { tag: 'text'; val: string }
  | { tag: 'optional-text'; val: string | undefined }
  | { tag: 'number'; val: bigint }
  | { tag: 'boolean'; val: boolean }
  | { tag: 'bytes'; val: Uint8Array }
  | { tag: 'notes'; val: NoteMeta[] }
  | { tag: 'note'; val: NoteMeta | undefined }
  | { tag: 'entries'; val: { name: string }[] }
  | {
      tag: 'tool';
      val: { stdout: string; stdoutBase64?: string; stderr: string };
    };

export interface BatchReply {
  index: number;
  value: BatchValue;
}

interface Cause {
  tag: string;
  val: string;
}

export interface BatchFailure {
  index: number;
  phase: 'validation' | 'execution' | 'result-limit';
  completed: number;
  replies: BatchReply[];
  cause: Cause;
}

// The scalar imports, looked up the way jco would.
type Imports = Record<string, Record<string, (...args: never[]) => unknown>>;

const utf8Length = (text: string) => new TextEncoder().encode(text).length;

function invalid(val: string): never {
  throw Object.assign(new Error(val), { payload: { tag: 'invalid', val } });
}

function inputs(op: BatchOperation): TextInput[] {
  switch (op.tag) {
    case 'log':
      return [op.val.message];
    case 'has-permission':
    case 'frontmatter':
    case 'notes-get':
    case 'storage-read':
    case 'storage-list':
    case 'storage-delete':
    case 'tool-available':
      return [op.val];
    case 'clock-format':
      return [
        op.val.timestamp,
        op.val.pattern,
        ...(op.val.locale ? [op.val.locale] : [])
      ];
    case 'clock-add':
      return [op.val.timestamp];
    case 'storage-write':
      return [op.val.path, op.val.contents];
    case 'tool-run':
      return [
        op.val.toolId,
        ...op.val.args,
        ...(op.val.stdin ? [op.val.stdin] : [])
      ];
    default:
      return [];
  }
}

const TEXT_PRODUCERS = new Set([
  'uuid',
  'now',
  'clock-add',
  'clock-format',
  'frontmatter',
  'storage-read'
]);

/** The whole plan's references, counts and literal size, before anything runs. */
function validate(commands: BatchCommand[]): [number, string] | undefined {
  if (commands.length > MAX_COMMANDS)
    return [0, `batch: at most ${MAX_COMMANDS} commands`];
  const tooMany = `batch: at most ${MAX_TEXT_INPUTS} text inputs`;
  let size = 0;
  let count = 0;
  for (const [index, { operation }] of commands.entries()) {
    if (
      operation.tag === 'tool-run' &&
      operation.val.args.length > MAX_TEXT_INPUTS
    )
      return [index, tooMany];
    const args = inputs(operation);
    count += args.length;
    if (count > MAX_TEXT_INPUTS) return [index, tooMany];
    for (const input of args) {
      if (input.tag === 'literal') size += utf8Length(input.val);
      else if (
        input.val >= index ||
        !TEXT_PRODUCERS.has(commands[input.val].operation.tag)
      )
        return [
          index,
          'batch: reference must point to an earlier text-producing operation'
        ];
    }
    if (size > MAX_INPUT_BYTES)
      return [index, 'batch: literal input exceeds 1 MiB'];
  }
  return undefined;
}

function text(input: TextInput, values: BatchValue[]): string {
  if (input.tag === 'literal') return input.val;
  const value = values[input.val];
  if (value.tag === 'text') return value.val;
  if (value.tag === 'optional-text' && value.val !== undefined)
    return value.val;
  invalid('batch: reference has no text value');
}

function dispatch(
  imports: Imports,
  op: BatchOperation,
  values: BatchValue[]
): BatchValue {
  const get = (input: TextInput) => text(input, values);
  const host = (iface: string, name: string, ...args: unknown[]) =>
    (
      imports[`mindstream:plugin/${iface}`][name] as (
        ...a: unknown[]
      ) => unknown
    )(...args);
  switch (op.tag) {
    case 'log':
      host('runtime', 'log', op.val.level, get(op.val.message));
      return { tag: 'none' };
    case 'uuid':
      return { tag: 'text', val: host('runtime', 'uuid') as string };
    case 'random-bytes':
      return {
        tag: 'bytes',
        val: host('runtime', 'randomBytes', op.val) as Uint8Array
      };
    case 'has-permission':
      return {
        tag: 'boolean',
        val: host('runtime', 'hasPermission', get(op.val)) as boolean
      };
    case 'now-millis':
      return { tag: 'number', val: host('clock', 'nowMillis') as bigint };
    case 'now':
      return { tag: 'text', val: host('clock', 'now') as string };
    case 'clock-format':
      return {
        tag: 'text',
        val: host(
          'clock',
          'format',
          get(op.val.timestamp),
          get(op.val.pattern),
          op.val.locale === undefined ? undefined : get(op.val.locale)
        ) as string
      };
    case 'clock-add':
      return {
        tag: 'text',
        val: host(
          'clock',
          'add',
          get(op.val.timestamp),
          op.val.amount,
          op.val.unit
        ) as string
      };
    case 'frontmatter':
      return {
        tag: 'text',
        val: host('markdown', 'frontmatter', get(op.val)) as string
      };
    case 'notes-all':
      return { tag: 'notes', val: host('notes', 'all') as NoteMeta[] };
    case 'notes-get':
      return {
        tag: 'note',
        val: host('notes', 'get', get(op.val)) as NoteMeta | undefined
      };
    case 'storage-read':
      return {
        tag: 'optional-text',
        val: host('storage', 'read', get(op.val)) as string | undefined
      };
    case 'storage-list':
      return {
        tag: 'entries',
        val: host('storage', 'list', get(op.val)) as { name: string }[]
      };
    case 'storage-write':
      host('storage', 'write', get(op.val.path), get(op.val.contents));
      return { tag: 'none' };
    case 'storage-delete':
      host('storage', 'delete', get(op.val));
      return { tag: 'none' };
    case 'tool-available':
      return {
        tag: 'boolean',
        val: host('native-tools', 'available', get(op.val)) as boolean
      };
    case 'tool-run':
      return {
        tag: 'tool',
        val: host('native-tools', 'run', get(op.val.toolId), {
          args: op.val.args.map(get),
          stdin: op.val.stdin === undefined ? undefined : get(op.val.stdin),
          timeoutMs: op.val.timeoutMs,
          outputBase64: op.val.outputBase64
        }) as Extract<BatchValue, { tag: 'tool' }>['val']
      };
  }
}

function noteSize(note: NoteMeta): number {
  return (
    64 +
    utf8Length(note.id) +
    utf8Length(note.title) +
    note.tags.reduce((sum, tag) => sum + utf8Length(tag) + 8, 0) +
    utf8Length(note.kind) +
    utf8Length(note.folderId ?? '') +
    utf8Length(note.folderPath) +
    utf8Length(note.created) +
    utf8Length(note.modified)
  );
}

/** `result_size`: what a result counts against the cumulative cap. */
function resultSize(value: BatchValue): number {
  switch (value.tag) {
    case 'text':
      return 32 + utf8Length(value.val);
    case 'optional-text':
      return 32 + utf8Length(value.val ?? '');
    case 'bytes':
      return 32 + value.val.length;
    case 'notes':
      return 32 + value.val.reduce((sum, note) => sum + noteSize(note), 0);
    case 'note':
      return 32 + (value.val ? noteSize(value.val) : 0);
    case 'entries':
      return (
        32 +
        value.val.reduce((sum, entry) => sum + 32 + utf8Length(entry.name), 0)
      );
    case 'tool':
      return (
        32 +
        32 +
        utf8Length(value.val.stdout) +
        utf8Length(value.val.stdoutBase64 ?? '') +
        utf8Length(value.val.stderr)
      );
    default:
      return 32;
  }
}

function kept(commands: BatchCommand[], values: BatchValue[]): BatchReply[] {
  return values.flatMap((value, index) =>
    commands[index].keep ? [{ index, value }] : []
  );
}

/** A WIT `err`: jco lowers a thrown object's `payload`. */
function fail(failure: BatchFailure): never {
  throw Object.assign(new Error(failure.cause.val), { payload: failure });
}

/** A scalar refusal's WIT error. Anything else is a trap and is rethrown. */
function cause(error: unknown): Cause {
  const payload = (error as { payload?: Cause } | null)?.payload;
  if (payload && typeof payload.tag === 'string') return payload;
  throw error;
}

/** `batch.execute`. Returns the kept replies or throws the failure record. */
export function executeBatch(
  imports: Imports,
  commands: BatchCommand[]
): BatchReply[] {
  const invalidPlan = validate(commands);
  if (invalidPlan)
    fail({
      index: invalidPlan[0],
      phase: 'validation',
      completed: 0,
      replies: [],
      cause: { tag: 'invalid', val: invalidPlan[1] }
    });
  const values: BatchValue[] = [];
  let size = 0;
  for (const [index, command] of commands.entries()) {
    let value: BatchValue;
    try {
      value = dispatch(imports, command.operation, values);
    } catch (error) {
      fail({
        index,
        phase: 'execution',
        completed: index,
        replies: kept(commands, values),
        cause: cause(error)
      });
    }
    size += resultSize(value);
    if (size > MAX_RESULT_BYTES)
      fail({
        index,
        phase: 'result-limit',
        completed: index + 1,
        replies: kept(commands, values),
        cause: { tag: 'invalid', val: 'batch: result data exceeds 8 MiB' }
      });
    values.push(value);
  }
  return kept(commands, values);
}
