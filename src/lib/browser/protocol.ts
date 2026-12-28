import { isBrowserCommand, type BrowserRequest } from './commands';
import { isTestVaultId } from './namespace';
import type { ImportReport } from '../api/notes-import';
import type { SearchFilters } from '../api/search';
export interface ProofReport {
  schemaVersion: number;
  sqliteVersion: string;
  journalMode: string;
  fts5: boolean;
  transactions: boolean;
  foreignKeys: boolean;
  crdt: boolean;
}

export interface BrowserBackup {
  archive: Blob;
  filename: string;
  counts: { notes: number; folders: number; assets_bytes: number };
  accountPresent: boolean;
}

/** What the worker that makes a backup answers, see `backup.worker.ts`. */
export type BackupReply =
  | { ok: true; backup: BrowserBackup }
  | { ok: false; error: StorageError };

/** What the user picked for a notes import. Paths are relative to the pick. */
export interface PickedSource {
  name: string;
  /** One export file, not a folder of notes. */
  single: boolean;
  files: { path: string; file: File }[];
}

export interface ImportProgressMessage {
  phase: string;
  /** Items processed, failures included. Not a count of notes written. */
  done: number;
  total: number;
  /**
   * Every report counter as of the last commit. A stopped run reports this
   * snapshot. Optional so a payload without it still parses.
   */
  committed?: ImportReport;
}

/** A request that reaches the sync server, see `src/lib/browser/remote.ts`. */
export interface RemoteArgs {
  command: string;
  args?: Record<string, unknown>;
  /** For a sign-in: keep the session on this device past this tab. */
  remember?: boolean;
}

export interface StorageMethods {
  open: {
    args:
      | undefined
      | {
          scope: 'vault';
          testId?: string;
          vaultId?: string;
          /** The app's language, for a test vault's sample notes. */
          language?: string;
          /** Emit a `partial: 'lock-acquired'` notice as soon as the vault lock is held. */
          notifyLock?: boolean;
        };
    result: void;
  };
  resetTestVault: { args: { testId: string; language?: string }; result: void };
  invoke: {
    args: BrowserRequest & {
      recoveryToken?: string;
      /** Answer with JSON text, and a file's bytes beside it. */
      rawJson?: boolean;
      /** What an upload or a PDF import stores. A Blob goes to the worker as a
       *  handle, so the page neither copies the bytes nor gives them away. */
      file?: Blob;
    };
    result: unknown;
  };
  receipt: { args: { id: string }; result: string | null };
  /** Hits arrive in `partial` messages, best first, before the result. */
  search: { args: { query: string; filters: SearchFilters }; result: void };
  /** The vault's database file as it is now, which `backup.worker.ts` makes a
   *  backup of. */
  backup: { args: undefined; result: Uint8Array };
  importBegin: { args: { archive: Blob }; result: unknown };
  importMerge: { args: { token: string }; result: unknown };
  importRestore: {
    args: { token: string; sameAccount: boolean };
    result: boolean;
  };
  importCleanup: { args: { token: string }; result: void };
  notesDetect: { args: { source: PickedSource }; result: unknown };
  notesImport: {
    args: {
      source: PickedSource;
      options: Record<string, unknown>;
      receiptToken?: string;
    };
    result: unknown;
  };
  notesImportReceipt: { args: { token: string }; result: unknown };
  prepareInterruptedWrite: { args: undefined; result: void };
  checkInterruptedWrite: { args: undefined; result: number };
  verify: { args: undefined; result: ProofReport };
  read: { args: undefined; result: string | null };
  write: { args: { body: string }; result: void };
  close: { args: undefined; result: void };
  /** Runs beside the queue: storage requests go on while it waits. */
  remote: { args: RemoteArgs; result: unknown };
}

export type StorageMethod = keyof StorageMethods;
export type StorageScope = 'proof' | 'vault' | 'both';
export const STORAGE_METHOD_SCOPE = {
  open: 'both',
  resetTestVault: 'vault',
  invoke: 'vault',
  receipt: 'vault',
  search: 'vault',
  backup: 'vault',
  importBegin: 'vault',
  importMerge: 'vault',
  importRestore: 'vault',
  importCleanup: 'vault',
  notesDetect: 'vault',
  notesImport: 'vault',
  notesImportReceipt: 'vault',
  prepareInterruptedWrite: 'proof',
  checkInterruptedWrite: 'proof',
  verify: 'proof',
  read: 'proof',
  write: 'proof',
  close: 'both',
  remote: 'vault'
} satisfies Record<StorageMethod, StorageScope>;
export type StorageRequest = {
  [K in StorageMethod]: {
    id: number;
    method: K;
    args: StorageMethods[K]['args'];
  };
}[StorageMethod];

const ERROR_CODES = [
  'io',
  'notFound',
  'refused',
  'database',
  'databaseBusy',
  'unsupported',
  'invalidArgument',
  'worker',
  'timeout',
  'closed'
] as const;
export type StorageErrorCode = (typeof ERROR_CODES)[number];

export interface StorageError {
  code: StorageErrorCode;
  message: string;
  reason?: string;
}

export type StorageResponse =
  | { id: number; ok: true; result: unknown }
  | { id: number; ok: true; json: string; bytes?: Uint8Array }
  | { id: number; ok: false; error: StorageError }
  | { id: number; partial: unknown }
  | { id?: undefined; progress: ImportProgressMessage }
  /** A request left something in the vault for a sync to send. */
  | { id?: undefined; changed: true }
  /** A running sync brought folders or notes. */
  | { id?: undefined; pulled: true };

const errorCodes = new Set<StorageErrorCode>(ERROR_CODES);

export function storageError(error: unknown): StorageError {
  if (
    typeof error === 'object' &&
    error !== null &&
    'code' in error &&
    errorCodes.has(error.code as StorageErrorCode) &&
    'message' in error &&
    typeof error.message === 'string'
  ) {
    return {
      code: error.code as StorageErrorCode,
      message: error.message,
      ...('reason' in error && typeof error.reason === 'string'
        ? { reason: error.reason }
        : {})
    };
  }
  return {
    code: 'worker',
    message: error instanceof Error ? error.message : String(error)
  };
}

function isPickedSource(value: unknown): value is PickedSource {
  const source = value as Partial<PickedSource> | null | undefined;
  return (
    typeof source?.name === 'string' &&
    typeof source.single === 'boolean' &&
    Array.isArray(source.files) &&
    source.files.every(
      (entry) => typeof entry?.path === 'string' && entry.file instanceof File
    )
  );
}

export function parseRequest(value: unknown): StorageRequest {
  if (!value || typeof value !== 'object')
    throw new Error('Invalid storage request');
  const request = value as Record<string, unknown>;
  if (!Number.isSafeInteger(request.id) || (request.id as number) < 1) {
    throw new Error('Invalid storage request ID');
  }
  if (
    typeof request.method !== 'string' ||
    !Object.hasOwn(STORAGE_METHOD_SCOPE, request.method)
  ) {
    throw new Error('Unknown storage method');
  }
  if (request.method === 'invoke') {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('command' in request.args) ||
      !isBrowserCommand(request.args.command) ||
      !('args' in request.args) ||
      !request.args.args ||
      typeof request.args.args !== 'object' ||
      Array.isArray(request.args.args)
    ) {
      throw new Error('Invalid vault operation');
    }
    if (
      'recoveryToken' in request.args &&
      request.args.recoveryToken !== undefined &&
      (typeof request.args.recoveryToken !== 'string' ||
        !request.args.recoveryToken.length ||
        request.args.recoveryToken.length > 128)
    )
      throw new Error('Invalid save receipt');
    if (
      'rawJson' in request.args &&
      request.args.rawJson !== undefined &&
      typeof request.args.rawJson !== 'boolean'
    )
      throw new Error('Invalid vault operation');
    if (
      'file' in request.args &&
      request.args.file !== undefined &&
      !(request.args.file instanceof Blob)
    )
      throw new Error('Invalid vault operation');
  } else if (request.method === 'receipt') {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('id' in request.args) ||
      typeof request.args.id !== 'string'
    )
      throw new Error('receipt requires a note id');
  } else if (request.method === 'search') {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('query' in request.args) ||
      typeof request.args.query !== 'string' ||
      !('filters' in request.args) ||
      !request.args.filters ||
      typeof request.args.filters !== 'object'
    )
      throw new Error('search requires a query and filters');
  } else if (
    request.method === 'notesDetect' ||
    request.method === 'notesImport'
  ) {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('source' in request.args) ||
      !isPickedSource(request.args.source) ||
      (request.method === 'notesImport' &&
        (!('options' in request.args) ||
          !request.args.options ||
          typeof request.args.options !== 'object' ||
          ('receiptToken' in request.args &&
            request.args.receiptToken !== undefined &&
            (typeof request.args.receiptToken !== 'string' ||
              !request.args.receiptToken.length ||
              request.args.receiptToken.length > 128))))
    )
      throw new Error('Import requires picked files');
  } else if (request.method === 'notesImportReceipt') {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('token' in request.args) ||
      typeof request.args.token !== 'string' ||
      !request.args.token.length ||
      request.args.token.length > 128
    )
      throw new Error('notesImportReceipt requires a token');
  } else if (request.method === 'importBegin') {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('archive' in request.args) ||
      !(request.args.archive instanceof Blob)
    )
      throw new Error('importBegin requires a backup file');
  } else if (
    request.method === 'importMerge' ||
    request.method === 'importCleanup' ||
    request.method === 'importRestore'
  ) {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('token' in request.args) ||
      typeof request.args.token !== 'string' ||
      !request.args.token ||
      (request.method === 'importRestore' &&
        (!('sameAccount' in request.args) ||
          typeof request.args.sameAccount !== 'boolean'))
    )
      throw new Error('Import requires a staged backup');
  } else if (request.method === 'resetTestVault') {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('testId' in request.args) ||
      !isTestVaultId(request.args.testId) ||
      !isLanguage(request.args)
    )
      throw new Error('Reset requires a valid test vault identifier');
  } else if (request.method === 'open') {
    if (
      request.args !== undefined &&
      (!request.args ||
        typeof request.args !== 'object' ||
        !('scope' in request.args) ||
        request.args.scope !== 'vault' ||
        !isLanguage(request.args) ||
        ('testId' in request.args &&
          request.args.testId !== undefined &&
          !isTestVaultId(request.args.testId)) ||
        ('vaultId' in request.args &&
          request.args.vaultId !== undefined &&
          (!isTestVaultId(request.args.vaultId) ||
            ('testId' in request.args && request.args.testId !== undefined))) ||
        ('notifyLock' in request.args &&
          request.args.notifyLock !== undefined &&
          typeof request.args.notifyLock !== 'boolean'))
    )
      throw new Error('Invalid storage scope');
  } else if (request.method === 'remote') {
    const args = request.args as Partial<RemoteArgs> | null | undefined;
    if (
      !args ||
      typeof args !== 'object' ||
      typeof args.command !== 'string' ||
      !/^[a-z_]{1,64}$/.test(args.command) ||
      (args.args !== undefined &&
        (!args.args ||
          typeof args.args !== 'object' ||
          Array.isArray(args.args))) ||
      (args.remember !== undefined && typeof args.remember !== 'boolean')
    )
      throw new Error('Invalid remote request');
  } else if (request.method === 'write') {
    if (
      !request.args ||
      typeof request.args !== 'object' ||
      !('body' in request.args) ||
      typeof request.args.body !== 'string'
    ) {
      throw new Error('write requires a string body');
    }
  } else if (request.args !== undefined) {
    throw new Error('This storage method does not accept arguments');
  }
  return request as StorageRequest;
}

function isLanguage(args: object): boolean {
  return (
    !('language' in args) ||
    args.language === undefined ||
    (typeof args.language === 'string' && args.language.length <= 35)
  );
}

export function parseResult<K extends StorageMethod>(
  method: K,
  value: unknown
): StorageMethods[K]['result'] {
  // The API layer validates these with the same parsers it uses for IPC.
  if (
    method === 'invoke' ||
    method === 'remote' ||
    method === 'importBegin' ||
    method === 'importMerge' ||
    method === 'notesDetect' ||
    method === 'notesImport' ||
    method === 'notesImportReceipt'
  )
    return value as StorageMethods[K]['result'];
  if (method === 'verify') {
    const r = value as Partial<ProofReport> | null;
    if (
      !r ||
      !Number.isSafeInteger(r.schemaVersion) ||
      typeof r.sqliteVersion !== 'string' ||
      typeof r.journalMode !== 'string' ||
      ['fts5', 'transactions', 'foreignKeys', 'crdt'].some(
        (key) => typeof r[key as keyof ProofReport] !== 'boolean'
      )
    ) {
      throw new Error('Invalid SQLite proof response');
    }
  } else if (method === 'checkInterruptedWrite') {
    if (!Number.isSafeInteger(value) || (value as number) < 0)
      throw new Error('Invalid interrupted-write report');
  } else if (method === 'importRestore') {
    if (typeof value !== 'boolean') throw new Error('Invalid restore response');
  } else if (method === 'backup') {
    if (!(value instanceof Uint8Array))
      throw new Error('Invalid backup response');
  } else if (method === 'read' || method === 'receipt') {
    if (value !== null && typeof value !== 'string')
      throw new Error('Invalid marker response');
  } else if (value !== undefined && value !== null) {
    throw new Error('Invalid storage response');
  }
  return value as StorageMethods[K]['result'];
}
