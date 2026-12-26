/**
 * Content statistics API. Mirror of src-tauri/src/content_stats.rs.
 *
 * The counts are made in Rust from the note's DB content (markdown `body`, or
 * `pdf_text` for PDFs) so the sidebar's "Words" stat and the History
 * "+N / −M words" delta share one definition and never drift — and note content
 * isn't shipped over IPC just to count it.
 */

import {
  assertNumber,
  assertRecord,
  TauriCommandName,
  invokeOrFallback
} from './core';
import { mockApi } from './mock-store';

export interface NoteContentStats {
  words: number;
  /** Different attachments the note's body names. */
  attachments: number;
}

export function noteContentStats(noteId: string): Promise<NoteContentStats> {
  return invokeOrFallback<NoteContentStats>(
    TauriCommandName.NoteContentStats,
    { noteId },
    () => mockApi.noteContentStats(noteId),
    (value) => {
      const raw = assertRecord(value, 'NoteContentStats');
      return {
        words: assertNumber(raw.words, 'NoteContentStats.words'),
        attachments: assertNumber(
          raw.attachments,
          'NoteContentStats.attachments'
        )
      };
    }
  );
}
