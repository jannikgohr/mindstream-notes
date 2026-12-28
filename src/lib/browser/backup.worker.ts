import { packBackup, type BackupParts } from './backup-archive';
import { storageError, type BackupReply } from './protocol';
import { wasmAssetUrl } from './wasm-asset';

/** `src-tauri/browser-wasm/src/backup_file.rs` */
interface BackupWasm {
  default(options: { module_or_path: string }): Promise<unknown>;
  VaultCopy: {
    open(vault: Uint8Array): {
      into_backup(): {
        report(): Omit<BackupParts, 'database'>;
        database(): Uint8Array;
      };
    };
  };
}

const worker = self as unknown as {
  onmessage: ((event: MessageEvent<Uint8Array>) => void) | null;
  postMessage(reply: BackupReply): void;
};

/** Chromium keeps a buffer nobody uses until it next collects garbage, which
 * can be after this worker ends. One sent to a closed channel is freed now. */
function drop(bytes: Uint8Array) {
  const { port1, port2 } = new MessageChannel();
  port1.postMessage(null, [bytes.buffer]);
  port1.close();
  port2.close();
}

/** Makes the one backup this worker lives for out of a copy of the vault. */
worker.onmessage = async ({ data }) => {
  try {
    const wasm = (await import(
      /* @vite-ignore */ wasmAssetUrl('storage.js')
    )) as BackupWasm;
    await wasm.default({ module_or_path: wasmAssetUrl('storage_bg.wasm') });
    const copy = wasm.VaultCopy.open(data);
    drop(data);
    const file = copy.into_backup();
    const backup = await packBackup({
      ...file.report(),
      database: file.database()
    });
    worker.postMessage({ ok: true, backup });
  } catch (error) {
    // Rust ends with a trap when an allocation fails.
    const outOfMemory =
      error instanceof WebAssembly.RuntimeError || error instanceof RangeError;
    worker.postMessage({
      ok: false,
      error: outOfMemory
        ? {
            code: 'worker',
            message:
              'There is not enough memory to back up this vault. Use Export vault instead.'
          }
        : storageError(error)
    });
  }
};
