import type {
  CreateNoteInput,
  Note,
  NoteLinks,
  NoteLinksAround,
  NoteSummary,
  SavedNote,
  UpdateNoteInput
} from '../api/notes';
import type {
  Collection,
  CreateCollectionInput,
  UpdateCollectionInput
} from '../api/collections';
import type { NoteContentStats } from '../api/content-stats';
import type { AccountRetention } from '../api/data';
import type { SearchFilters, SearchHit } from '../api/search';
import type {
  AssetSummary,
  UploadAssetInput,
  ImportPdfNoteInput,
  ImportInkPdfNoteInput
} from '../api/assets';
import type { Version, VersionAction, VersionSummary } from '../api/history';
import type { SaveSignatureInput, SignatureRecord } from '../api/signatures';
import type { BatchCounts, TreeChange, TreeItemRef } from '../api/tree-batch';
import type { DemoNote } from '../api/onboarding';
import type { PendingNoteEvents } from '../api/plugin-events';
import type {
  InkSubject,
  JobCounts,
  JobFailure,
  NewJob,
  QueuedJobRow,
  RecognizedPage,
  Removal,
  WriteOutcome,
  CheckedRequest
} from '../api/plugin-jobs';
import type {
  CarriedNoteData,
  IndexedNoteData,
  NoteDataSubject,
  NoteDataWriteOutcome
} from '../api/plugin-note-data';

type Operation<A, R> = { args: A; result: R };
type Empty = Record<string, never>;
type Id = { id: string };
type JsonBytes = { bytes?: number[] };
export interface BrowserCommands {
  load_tree: Operation<
    Empty,
    { collections: Collection[]; notes: NoteSummary[] }
  >;
  list_notes: Operation<{ includeTrashed?: boolean }, NoteSummary[]>;
  load_note: Operation<Id, Note>;
  create_note: Operation<
    { input: CreateNoteInput; sourceNoteId?: string },
    Note
  >;
  save_note: Operation<{ input: UpdateNoteInput }, SavedNote>;
  /** The body of a Markdown note with this state, or null for a state with
   *  content this version does not know. */
  render_markdown_state: Operation<{ state: number[] }, string | null>;
  trash_note: Operation<Id, void>;
  convert_note: Operation<{ id: string; folio: boolean }, Note>;
  restore_note: Operation<Id, void>;
  purge_note: Operation<Id, void>;
  set_note_favourite: Operation<{ id: string; favourite: boolean }, void>;
  list_collections: Operation<Empty, Collection[]>;
  create_collection: Operation<{ input: CreateCollectionInput }, Collection>;
  update_collection: Operation<{ input: UpdateCollectionInput }, Collection>;
  delete_collection: Operation<Id, void>;
  search_notes: Operation<
    { query: string; filters?: SearchFilters },
    SearchHit[]
  >;
  list_note_links: Operation<{ around?: NoteLinksAround }, NoteLinks[]>;
  deleted_notes_among: Operation<{ ids: string[] }, string[]>;
  note_content_stats: Operation<{ noteId: string }, NoteContentStats>;
  move_many: Operation<
    { items: TreeItemRef[]; targetCollectionId: string | null },
    TreeChange
  >;
  trash_many: Operation<{ items: TreeItemRef[] }, TreeChange>;
  restore_many: Operation<{ items: TreeItemRef[] }, TreeChange>;
  purge_many: Operation<{ items: TreeItemRef[] }, TreeChange>;
  // The app sends the file of these two beside the request.
  upload_drawing_asset: Operation<
    { input: Omit<UploadAssetInput, 'file'> & JsonBytes },
    AssetSummary
  >;
  bring_inserted_assets: Operation<
    { noteId: string; sourceNoteId: string; text: string },
    boolean
  >;
  fetch_drawing_asset: Operation<
    { noteId: string; id: string },
    AssetSummary & { bytes: Uint8Array | number[] }
  >;
  import_pdf_note: Operation<
    { input: Omit<ImportPdfNoteInput, 'file'> & JsonBytes },
    Note
  >;
  import_ink_pdf_note: Operation<{ input: ImportInkPdfNoteInput }, Note>;
  sweep_unreferenced_markdown_assets: Operation<Empty, number>;
  capture_note_version: Operation<
    {
      noteId: string;
      noteKind: Note['note_kind'];
      action: VersionAction;
      refVersionId: string | null;
      markdown: string;
    },
    VersionSummary | null
  >;
  capture_current_note_version: Operation<
    { noteId: string; action: VersionAction; refVersionId: string | null },
    VersionSummary | null
  >;
  list_note_versions: Operation<{ noteId: string }, VersionSummary[]>;
  load_note_version: Operation<{ versionId: string }, Version>;
  prune_note_versions: Operation<{ retentionDays: number | null }, number>;
  list_signatures: Operation<Empty, SignatureRecord[]>;
  save_signature: Operation<{ input: SaveSignatureInput }, SignatureRecord>;
  delete_signature: Operation<Id, void>;
  insert_demo_notes: Operation<{ notes: DemoNote[] }, string[]>;
  trash_counts: Operation<{ olderThanDays?: number }, BatchCounts>;
  empty_trash: Operation<Empty, BatchCounts>;
  sweep_trash_retention: Operation<
    { days: number; signedIn?: boolean },
    number
  >;
  settle_trash_retention: Operation<
    { days: number | null; signedIn: boolean },
    AccountRetention
  >;
  choose_trash_retention: Operation<
    { days: number; shown: number | null },
    AccountRetention
  >;
  pdf_notes_missing_text: Operation<Empty, string[]>;
  pdf_note_needs_text: Operation<{ noteId: string }, boolean>;
  set_pdf_text: Operation<
    { noteId: string; text: string; expectedSignature?: string },
    void
  >;
  pdf_page_text: Operation<
    { assetId: string; pageIndex: number; text?: string },
    string | null
  >;
  drawing_save_ink_state: Operation<
    { noteId: string; yrsState: number[] },
    void
  >;
  plugin_events_pending: Operation<
    {
      pluginId: string;
      export: string;
      settings: Record<string, unknown>;
      noteKinds?: string[];
      settleMs: number;
      limit: number;
    },
    PendingNoteEvents
  >;
  plugin_events_commit: Operation<
    { pluginId: string; export: string; generation: string; revision: number },
    void
  >;
  plugin_events_forget: Operation<{ pluginId: string }, void>;
  plugin_jobs_queue: Operation<{ pluginId: string; jobs: NewJob[] }, boolean>;
  plugin_jobs_ready: Operation<Empty, string[]>;
  plugin_jobs_claim: Operation<{ pluginId: string }, QueuedJobRow | null>;
  plugin_jobs_is_running: Operation<{ id: number }, boolean>;
  plugin_jobs_finish: Operation<{ id: number }, void>;
  plugin_jobs_fail: Operation<{ id: number; error: string }, void>;
  plugin_jobs_retry_later: Operation<{ id: number }, boolean>;
  plugin_jobs_recover: Operation<Empty, void>;
  plugin_jobs_release: Operation<{ id: number }, void>;
  plugin_jobs_check_request: Operation<
    { output: unknown; destination?: string },
    CheckedRequest
  >;
  plugin_jobs_counts: Operation<{ pluginId: string }, JobCounts>;
  plugin_jobs_failures: Operation<{ pluginId: string }, JobFailure[]>;
  plugin_jobs_retry: Operation<{ pluginId: string; id: number }, void>;
  plugin_jobs_dismiss: Operation<{ pluginId: string; id: number }, void>;
  plugin_jobs_cancel_all: Operation<{ pluginId: string }, void>;
  plugin_jobs_forget: Operation<{ pluginId: string }, void>;
  ink_subject: Operation<
    { pluginId: string; noteId: string; render?: string },
    InkSubject | null
  >;
  ink_set_recognized_text: Operation<
    {
      pluginId: string;
      noteId: string;
      pageId: string;
      signature: string;
      text: string;
    },
    WriteOutcome
  >;
  ink_recognized_text: Operation<{ noteId: string }, RecognizedPage[]>;
  ink_remove_recognized_text: Operation<{ apply: boolean }, Removal>;
  ink_active_recognizer: Operation<Empty, string | null>;
  ink_set_active_recognizer: Operation<{ pluginId: string | null }, void>;
  ink_recognizer_enabled: Operation<{ pluginId: string }, void>;
  note_data_subject: Operation<
    { pluginId: string; noteId: string },
    NoteDataSubject | null
  >;
  note_data_write: Operation<
    { pluginId: string; noteId: string; writes: [string, string | null][] },
    NoteDataWriteOutcome
  >;
  note_data_carried: Operation<{ noteId: string }, CarriedNoteData[]>;
  note_data_index: Operation<{ pluginId: string }, IndexedNoteData[]>;
  note_data_lookup: Operation<
    { pluginId: string; key: string; json: string },
    string | null
  >;
  note_data_remove: Operation<{ noteId: string; pluginId: string }, void>;
  ink_recognizer_disabled: Operation<
    { pluginId: string; others: string[] },
    void
  >;
}
export type BrowserCommand = keyof BrowserCommands;
export type BrowserRequest = {
  [K in BrowserCommand]: { command: K; args: BrowserCommands[K]['args'] };
}[BrowserCommand];
const commands = {
  load_tree: true,
  list_notes: true,
  load_note: true,
  create_note: true,
  save_note: true,
  render_markdown_state: true,
  trash_note: true,
  convert_note: true,
  restore_note: true,
  purge_note: true,
  set_note_favourite: true,
  list_collections: true,
  create_collection: true,
  update_collection: true,
  delete_collection: true,
  search_notes: true,
  list_note_links: true,
  deleted_notes_among: true,
  note_content_stats: true,
  move_many: true,
  trash_many: true,
  restore_many: true,
  purge_many: true,
  upload_drawing_asset: true,
  bring_inserted_assets: true,
  fetch_drawing_asset: true,
  import_pdf_note: true,
  import_ink_pdf_note: true,
  sweep_unreferenced_markdown_assets: true,
  capture_note_version: true,
  capture_current_note_version: true,
  list_note_versions: true,
  load_note_version: true,
  prune_note_versions: true,
  list_signatures: true,
  save_signature: true,
  delete_signature: true,
  insert_demo_notes: true,
  trash_counts: true,
  empty_trash: true,
  sweep_trash_retention: true,
  settle_trash_retention: true,
  choose_trash_retention: true,
  pdf_notes_missing_text: true,
  pdf_note_needs_text: true,
  set_pdf_text: true,
  pdf_page_text: true,
  drawing_save_ink_state: true,
  plugin_events_pending: true,
  plugin_events_commit: true,
  plugin_events_forget: true,
  plugin_jobs_queue: true,
  plugin_jobs_ready: true,
  plugin_jobs_claim: true,
  plugin_jobs_is_running: true,
  plugin_jobs_finish: true,
  plugin_jobs_fail: true,
  plugin_jobs_retry_later: true,
  plugin_jobs_recover: true,
  plugin_jobs_release: true,
  plugin_jobs_check_request: true,
  plugin_jobs_counts: true,
  plugin_jobs_failures: true,
  plugin_jobs_retry: true,
  plugin_jobs_dismiss: true,
  plugin_jobs_cancel_all: true,
  plugin_jobs_forget: true,
  ink_subject: true,
  ink_set_recognized_text: true,
  ink_recognized_text: true,
  ink_remove_recognized_text: true,
  ink_active_recognizer: true,
  ink_set_active_recognizer: true,
  ink_recognizer_enabled: true,
  ink_recognizer_disabled: true,
  note_data_subject: true,
  note_data_write: true,
  note_data_carried: true,
  note_data_index: true,
  note_data_lookup: true,
  note_data_remove: true
} satisfies Record<BrowserCommand, true>;
export function isBrowserCommand(command: unknown): command is BrowserCommand {
  return typeof command === 'string' && Object.hasOwn(commands, command);
}
export function browserStorageEnabled(): boolean {
  return (
    import.meta.env.MODE !== 'test' &&
    import.meta.env.VITE_BROWSER_MOCKS !== '1'
  );
}
