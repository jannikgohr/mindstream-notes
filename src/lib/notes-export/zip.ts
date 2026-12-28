/**
 * Zip target for the vault export. A browser has no folder to write into on
 * every engine, so its export becomes one archive: streamed to a file the
 * user picked where the browser allows it, or held in memory and downloaded.
 *
 * Note titles become archive paths, and some of those notes can come from
 * other people through a shared folder, so a path that could leave the
 * extraction folder is refused here, as the native writer does on disk.
 *
 * The browser's backup worker packs backups with this module, so it must not
 * import Svelte state such as the i18n store: runes don't exist in a worker.
 */

import { Zip, ZipDeflate, ZipPassThrough } from 'fflate';

/**
 * fflate writes no ZIP64 records, so sizes and offsets have to fit in 32 bits.
 * This stops short of 4 GiB to leave room for the headers.
 */
const MAX_ZIP_BYTES = 4_000_000_000;
/** The entry count is a 16-bit field for the same reason. */
const MAX_ZIP_ENTRIES = 0xffff;
/** Text and databases are worth compressing. Images and PDFs are already. */
const COMPRESSIBLE = /\.(md|json|excalidraw|typ|db)$/i;

/**
 * How much is compressed at a time. fflate allocates about twice what it is
 * given, which is a lot for a backup's database.
 */
const DEFLATE_BYTES = 1 << 20;

/** A browser can keep a Blob outside the page's memory, so what is finished
 * goes into one from this size on. */
const BLOB_BYTES = 1 << 24;

/**
 * How much a streamed archive collects before it writes. Every write to a
 * picked file goes to another process, and a small note makes several chunks.
 */
const SINK_CHUNK_BYTES = 1 << 20;

/** Where a streamed archive goes, such as a picked file's writable stream. */
export interface ZipSink {
  write(chunk: Uint8Array): Promise<void>;
  close(): Promise<void>;
}

/** Feeds entries into an fflate archive with the export's path and size rules. */
function createZipWriter(onChunk: (chunk: Uint8Array) => void) {
  let failure: Error | null = null;
  const zip = new Zip((error, chunk) => {
    if (error) failure = error;
    else onChunk(chunk);
  });
  let entries = 0;
  let total = 0;

  return {
    add(relativePath: string, bytes: Uint8Array): void {
      const segments = relativePath.split('/');
      if (
        relativePath.includes('\\') ||
        segments.some((segment) => segment === '' || segment === '..')
      ) {
        throw new Error(`Export path escapes the archive: ${relativePath}`);
      }
      if (
        entries + 1 > MAX_ZIP_ENTRIES ||
        total + bytes.length > MAX_ZIP_BYTES
      ) {
        throw new Error('The export is too large for a zip file');
      }
      entries += 1;
      total += bytes.length;
      const compress = COMPRESSIBLE.test(relativePath);
      const entry = compress
        ? new ZipDeflate(relativePath)
        : new ZipPassThrough(relativePath);
      zip.add(entry);
      let rest = bytes as Uint8Array<ArrayBuffer>;
      while (compress && rest.length > DEFLATE_BYTES) {
        entry.push(rest.subarray(0, DEFLATE_BYTES));
        rest = rest.subarray(DEFLATE_BYTES);
      }
      entry.push(rest, true);
      if (failure) throw failure;
    },

    end(): void {
      zip.end();
      if (failure) throw failure;
    }
  };
}

/** An archive built in memory, returned as one Blob. */
export function createExportZip() {
  const blobs: Blob[] = [];
  let parts: Uint8Array<ArrayBuffer>[] = [];
  let partBytes = 0;
  const zip = createZipWriter((chunk) => {
    parts.push(chunk as Uint8Array<ArrayBuffer>);
    partBytes += chunk.length;
    if (partBytes < BLOB_BYTES) return;
    blobs.push(new Blob(parts));
    parts = [];
    partBytes = 0;
  });

  return {
    async write(relativePath: string, bytes: Uint8Array): Promise<void> {
      zip.add(relativePath, bytes);
    },

    finish(): Blob {
      zip.end();
      return new Blob([...blobs, ...parts], { type: 'application/zip' });
    }
  };
}

/**
 * An archive streamed to `sink` in chunks of about 1 MiB. A `write` that fills
 * a chunk resolves once the sink has taken it, so memory holds one file and
 * one chunk at a time rather than the whole vault.
 */
export function createStreamingExportZip(sink: ZipSink) {
  let pending: Promise<void> = Promise.resolve();
  let waiting: Uint8Array[] = [];
  let waitingBytes = 0;

  const send = (chunk: Uint8Array) => {
    pending = pending.then(() => sink.write(chunk));
  };
  const sendWaiting = () => {
    if (waitingBytes === 0) return;
    const joined = new Uint8Array(waitingBytes);
    let offset = 0;
    for (const chunk of waiting) {
      joined.set(chunk, offset);
      offset += chunk.length;
    }
    waiting = [];
    waitingBytes = 0;
    send(joined);
  };
  const zip = createZipWriter((chunk) => {
    if (chunk.length >= SINK_CHUNK_BYTES) {
      sendWaiting();
      send(chunk);
      return;
    }
    waiting.push(chunk);
    waitingBytes += chunk.length;
    if (waitingBytes >= SINK_CHUNK_BYTES) sendWaiting();
  });

  return {
    async write(relativePath: string, bytes: Uint8Array): Promise<void> {
      zip.add(relativePath, bytes);
      await pending;
    },

    async finish(): Promise<void> {
      zip.end();
      sendWaiting();
      await pending;
      await sink.close();
    }
  };
}
