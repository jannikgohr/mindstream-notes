/**
 * Plugin storage for builds without the Rust backend. The app keeps a
 * plugin's files in `<vault>/plugin-data/<plugin id>`; the browser keeps them
 * at the same place inside the vault's OPFS directory, so deleting the vault
 * deletes them with it.
 *
 * Host calls are synchronous and OPFS is not. A call therefore works on a copy
 * of the plugin's files read before it starts, and its changes are written
 * back in order once it returns. Each change is also reported as it happens,
 * so the page can write back a call it had to end. Paths, refusals and listing order follow
 * `storage_*` in `src-tauri/plugin-runtime/src/host.rs` and `paths.rs`.
 */

/** `MAX_STORAGE_FILE_BYTES` in host.rs. */
export const MAX_STORAGE_FILE_BYTES = 4 * 1024 * 1024;

type ErrorTag = 'invalid' | 'failed';

function refuse(tag: ErrorTag, val: string): never {
  throw Object.assign(new Error(val), { payload: { tag, val } });
}

interface FileNode {
  text: string;
  bytes: number;
}
type Dir = Map<string, Node>;
type Node = FileNode | Dir;

const isDir = (node: Node | undefined): node is Dir => node instanceof Map;
const utf8Length = (text: string) => new TextEncoder().encode(text).length;

/** `split_rel_path`, including how Rust's `Path::components` reads `.`. */
export function splitStoragePath(path: string, allowEmpty: boolean): string[] {
  const unsafe = () =>
    refuse('invalid', `unsafe plugin storage path '${path}'`);
  if (path.startsWith('/') || path.includes('\\')) unsafe();
  const trimmed = path.replace(/\/+$/, '');
  if (trimmed === '') {
    if (allowEmpty) return [];
    refuse('invalid', 'plugin storage path is empty');
  }
  const out: string[] = [];
  trimmed.split('/').forEach((part, i) => {
    // `a//b` and `a/./b` have the components `a` and `b`; a leading `.` is
    // a component of its own.
    if (part === '' || (part === '.' && i > 0)) return;
    if (part === '.' || part === '..') unsafe();
    if (!/^[A-Za-z0-9._-]+$/.test(part))
      refuse('invalid', `unsafe plugin storage path segment '${part}'`);
    out.push(part);
  });
  return out;
}

/** `storage.entry`, as jco lowers it. */
export interface StorageEntry {
  name: string;
  isDir: boolean;
  sizeBytes: bigint;
}

export type StorageChange =
  | { kind: 'write'; path: string[]; text: string }
  | { kind: 'delete'; path: string[] };

/** One plugin's files for one call, and what the call changed. */
export class PluginFiles {
  readonly changes: StorageChange[] = [];

  constructor(
    private readonly root: Dir = new Map(),
    private readonly onChange?: (change: StorageChange) => void
  ) {}

  private record(change: StorageChange): void {
    this.changes.push(change);
    this.onChange?.(change);
  }

  private find(path: string[]): Node | undefined {
    let node: Node | undefined = this.root;
    for (const name of path) node = isDir(node) ? node.get(name) : undefined;
    return node;
  }

  /** `storage_read`: a directory or a missing file reads as nothing. */
  read(rel: string): string | undefined {
    const node = this.find(splitStoragePath(rel, false));
    if (!node || isDir(node)) return undefined;
    if (node.bytes > MAX_STORAGE_FILE_BYTES)
      refuse(
        'invalid',
        `storage.read: '${rel}' is larger than ${MAX_STORAGE_FILE_BYTES} bytes`
      );
    return node.text;
  }

  /** `storage_list`: sorted by name. A missing directory lists as empty. */
  list(rel: string): StorageEntry[] {
    const node = this.find(splitStoragePath(rel, true));
    if (!isDir(node)) return [];
    // Names are ASCII, so code unit order is Rust's byte order.
    return [...node]
      .map(([name, child]) => ({
        name,
        isDir: isDir(child),
        // A directory's own size is whatever the filesystem says on the app.
        sizeBytes: BigInt(isDir(child) ? 0 : child.bytes)
      }))
      .sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  }

  /** `storage_write`, after its permission and size checks. */
  write(rel: string, contents: string): void {
    const path = splitStoragePath(rel, false);
    let dir = this.root;
    for (const [i, name] of path.slice(0, -1).entries()) {
      const next = dir.get(name) ?? new Map();
      if (!isDir(next))
        refuse('failed', `'${path.slice(0, i + 1).join('/')}' is a file`);
      dir.set(name, next);
      dir = next;
    }
    const name = path[path.length - 1];
    if (isDir(dir.get(name))) refuse('failed', `'${rel}' is a directory`);
    dir.set(name, { text: contents, bytes: utf8Length(contents) });
    this.record({ kind: 'write', path, text: contents });
  }

  /** `storage_delete`: removes a file or a tree. Nothing there succeeds. */
  delete(rel: string): void {
    const path = splitStoragePath(rel, false);
    const parent = this.find(path.slice(0, -1));
    const name = path[path.length - 1];
    if (!isDir(parent) || !parent.has(name)) return;
    parent.delete(name);
    this.record({ kind: 'delete', path });
  }
}

/** Where a plugin's files live in OPFS. */
function location(directory: string, pluginId: string): string[] {
  return [directory, 'plugin-data', pluginId];
}

async function openDirectory(
  from: FileSystemDirectoryHandle,
  path: string[],
  create: boolean
): Promise<FileSystemDirectoryHandle | undefined> {
  let dir = from;
  for (const name of path) {
    try {
      dir = await dir.getDirectoryHandle(name, { create });
    } catch (error) {
      if (
        !create &&
        error instanceof DOMException &&
        (error.name === 'NotFoundError' || error.name === 'TypeMismatchError')
      )
        return undefined;
      throw error;
    }
  }
  return dir;
}

type Listable = FileSystemDirectoryHandle & {
  values(): AsyncIterable<FileSystemHandle>;
};

async function readDirectory(handle: FileSystemDirectoryHandle): Promise<Dir> {
  const dir: Dir = new Map();
  for await (const entry of (handle as Listable).values()) {
    if (entry.kind === 'directory')
      dir.set(
        entry.name,
        await readDirectory(entry as FileSystemDirectoryHandle)
      );
    else {
      const file = await (entry as FileSystemFileHandle).getFile();
      // Never more than a write allows, so a larger file is not read in.
      dir.set(entry.name, {
        // `file.text()` would drop a leading BOM, which Rust keeps.
        text:
          file.size > MAX_STORAGE_FILE_BYTES
            ? ''
            : new TextDecoder('utf-8', { ignoreBOM: true }).decode(
                await file.arrayBuffer()
              ),
        bytes: file.size
      });
    }
  }
  return dir;
}

/** The plugin's files in the vault at `directory`, as they are now. */
export async function loadPluginFiles(
  directory: string,
  pluginId: string,
  onChange?: (change: StorageChange) => void
): Promise<PluginFiles> {
  const root = await navigator.storage.getDirectory();
  const dir = await openDirectory(root, location(directory, pluginId), false);
  return new PluginFiles(dir ? await readDirectory(dir) : undefined, onChange);
}

interface SyncAccessHandle {
  truncate(size: number): void;
  write(buffer: Uint8Array, options: { at: number }): number;
  flush(): void;
  close(): void;
}

/**
 * Write a call's changes back, in the order it made them. Sync access
 * handles exist in every browser with OPFS, `createWritable` does not, and
 * this runs in the plugin's dedicated Worker, where they are allowed.
 */
export async function savePluginFiles(
  directory: string,
  pluginId: string,
  changes: readonly StorageChange[]
): Promise<void> {
  if (changes.length === 0) return;
  const root = await navigator.storage.getDirectory();
  const base = (await openDirectory(
    root,
    location(directory, pluginId),
    true
  ))!;
  for (const change of changes) {
    const name = change.path[change.path.length - 1];
    const parents = change.path.slice(0, -1);
    if (change.kind === 'delete') {
      const parent = await openDirectory(base, parents, false);
      try {
        await parent?.removeEntry(name, { recursive: true });
      } catch (error) {
        if (!(error instanceof DOMException && error.name === 'NotFoundError'))
          throw error;
      }
      continue;
    }
    const parent = (await openDirectory(base, parents, true))!;
    const file = await parent.getFileHandle(name, { create: true });
    const handle = await (
      file as FileSystemFileHandle & {
        createSyncAccessHandle(): Promise<SyncAccessHandle>;
      }
    ).createSyncAccessHandle();
    try {
      const bytes = new TextEncoder().encode(change.text);
      handle.truncate(0);
      // Chromium may write less than it was given.
      if (handle.write(bytes, { at: 0 }) !== bytes.length)
        throw new Error(
          `plugin storage: '${change.path.join('/')}' was not written in full`
        );
      handle.flush();
    } finally {
      handle.close();
    }
  }
}
