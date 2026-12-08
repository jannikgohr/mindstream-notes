// Generated from plugin-sdk/wit by scripts/generate-types.mjs.
// QuickJS uses null for options and number for i64/u64. Do not edit by hand.

declare module 'mindstream:plugin/batch@0.1.0' {
  /**
   * At most 128 commands, 1024 text inputs, 1 MiB literal data, 8 MiB cumulative
   * result data. Whole-plan reference/size validation precedes execution.
   * Ordered, stop on first error, no rollback of completed side effects.
   * An execution error may follow partial effects in the stopping operation.
   * A result-limit error follows a successful handler whose result is rejected.
   * Cancellation/deadline trap the guest, including between operations.
   * An empty batch succeeds. Plan-wide errors also use index 0.
   */
  export function execute(commands: Array<Command>): Array<Reply>;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
  export type NoteMeta = import('mindstream:plugin/types@0.1.0').NoteMeta;
  export type LogLevel = import('mindstream:plugin/runtime@0.1.0').LogLevel;
  export type TimeUnit = import('mindstream:plugin/clock@0.1.0').TimeUnit;
  export type Entry = import('mindstream:plugin/storage@0.1.0').Entry;
  export type RunOutput =
    import('mindstream:plugin/native-tools@0.1.0').RunOutput;
  /**
   * A literal or an earlier text/available optional-text result.
   * References are indices into commands, including commands not kept.
   */
  export type TextInput = TextInputLiteral | TextInputPrevious;
  export interface TextInputLiteral {
    tag: 'literal';
    val: string;
  }
  export interface TextInputPrevious {
    tag: 'previous';
    val: number;
  }
  export interface LogRequest {
    level: LogLevel;
    message: TextInput;
  }
  export interface FormatRequest {
    timestamp: TextInput;
    pattern: TextInput;
    locale: TextInput | null;
  }
  export interface AddRequest {
    timestamp: TextInput;
    amount: number;
    unit: TimeUnit;
  }
  export interface WriteRequest {
    path: TextInput;
    contents: TextInput;
  }
  export interface ToolRequest {
    toolId: TextInput;
    args: Array<TextInput>;
    stdin: TextInput | null;
    timeoutMs: number | null;
    outputBase64: boolean;
  }
  export type Operation =
    | OperationLog
    | OperationUuid
    | OperationRandomBytes
    | OperationHasPermission
    | OperationNowMillis
    | OperationNow
    | OperationClockFormat
    | OperationClockAdd
    | OperationFrontmatter
    | OperationNotesAll
    | OperationNotesGet
    | OperationStorageRead
    | OperationStorageList
    | OperationStorageWrite
    | OperationStorageDelete
    | OperationToolAvailable
    | OperationToolRun;
  export interface OperationLog {
    tag: 'log';
    val: LogRequest;
  }
  export interface OperationUuid {
    tag: 'uuid';
  }
  export interface OperationRandomBytes {
    tag: 'random-bytes';
    val: number;
  }
  export interface OperationHasPermission {
    tag: 'has-permission';
    val: TextInput;
  }
  export interface OperationNowMillis {
    tag: 'now-millis';
  }
  export interface OperationNow {
    tag: 'now';
  }
  export interface OperationClockFormat {
    tag: 'clock-format';
    val: FormatRequest;
  }
  export interface OperationClockAdd {
    tag: 'clock-add';
    val: AddRequest;
  }
  export interface OperationFrontmatter {
    tag: 'frontmatter';
    val: TextInput;
  }
  export interface OperationNotesAll {
    tag: 'notes-all';
  }
  export interface OperationNotesGet {
    tag: 'notes-get';
    val: TextInput;
  }
  export interface OperationStorageRead {
    tag: 'storage-read';
    val: TextInput;
  }
  export interface OperationStorageList {
    tag: 'storage-list';
    val: TextInput;
  }
  export interface OperationStorageWrite {
    tag: 'storage-write';
    val: WriteRequest;
  }
  export interface OperationStorageDelete {
    tag: 'storage-delete';
    val: TextInput;
  }
  export interface OperationToolAvailable {
    tag: 'tool-available';
    val: TextInput;
  }
  export interface OperationToolRun {
    tag: 'tool-run';
    val: ToolRequest;
  }
  /**
   * Only kept results cross back to the guest. All results remain available
   * to backward references until this execute call ends.
   */
  export interface Command {
    operation: Operation;
    keep: boolean;
  }
  export type Value =
    | ValueNone
    | ValueText
    | ValueOptionalText
    | ValueNumber
    | ValueBoolean
    | ValueBytes
    | ValueNotes
    | ValueNote
    | ValueEntries
    | ValueTool;
  export interface ValueNone {
    tag: 'none';
  }
  export interface ValueText {
    tag: 'text';
    val: string;
  }
  export interface ValueOptionalText {
    tag: 'optional-text';
    val: string | null;
  }
  export interface ValueNumber {
    tag: 'number';
    val: number;
  }
  export interface ValueBoolean {
    tag: 'boolean';
    val: boolean;
  }
  export interface ValueBytes {
    tag: 'bytes';
    val: Uint8Array;
  }
  export interface ValueNotes {
    tag: 'notes';
    val: Array<NoteMeta>;
  }
  export interface ValueNote {
    tag: 'note';
    val: NoteMeta | null;
  }
  export interface ValueEntries {
    tag: 'entries';
    val: Array<Entry>;
  }
  export interface ValueTool {
    tag: 'tool';
    val: RunOutput;
  }
  export interface Reply {
    index: number;
    value: Value;
  }
  /**
   * # Variants
   *
   * ## `"validation"`
   *
   * ## `"execution"`
   *
   * ## `"result-limit"`
   */
  export type FailurePhase = 'validation' | 'execution' | 'result-limit';
  export interface Failure {
    /**
     * Zero-based stopping command, or 0 for a plan-wide validation error.
     */
    index: number;
    phase: FailurePhase;
    /**
     * Number of prefix operations whose handlers returned successfully.
     * Zero on validation failure; index on execution failure; index + 1
     * on result-limit failure. This is not a durability/rollback promise.
     */
    completed: number;
    /**
     * Kept results from the accepted prefix, with original command indices.
     * The oversized stopping result is omitted on result-limit failure.
     */
    replies: Array<Reply>;
    cause: Error;
  }
}

declare module 'mindstream:plugin/clock@0.1.0' {
  /**
   * Milliseconds since the Unix epoch.
   */
  export function nowMillis(): number;
  /**
   * The current local time as RFC 3339, with the local UTC offset.
   */
  export function now(): string;
  /**
   * Format an RFC 3339 timestamp in local time with moment-style tokens:
   * `YYYY YY MMMM MMM MM M DD D dddd ddd HH H hh h mm m ss s A a` and
   * `[literal]`. `locale` picks month and weekday names. `de...` gives
   * German, anything else English.
   */
  export function format(
    timestamp: string,
    pattern: string,
    locale: string | null
  ): string;
  /**
   * Shift an RFC 3339 timestamp by `amount` units in local time and return
   * RFC 3339. Months and years clamp the day to the target month's length.
   */
  export function add(
    timestamp: string,
    amount: number,
    unit: TimeUnit
  ): string;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
  /**
   * # Variants
   *
   * ## `"second"`
   *
   * ## `"minute"`
   *
   * ## `"hour"`
   *
   * ## `"day"`
   *
   * ## `"week"`
   *
   * ## `"month"`
   *
   * ## `"year"`
   */
  export type TimeUnit =
    | 'second'
    | 'minute'
    | 'hour'
    | 'day'
    | 'week'
    | 'month'
    | 'year';
}

declare module 'mindstream:plugin/ink@0.1.0' {
  export function pages(note: string): NotePages;
  /**
   * The page's strokes as PNG: cropped to their bounds with 24 px of
   * padding, on white, at most 1600 px per side. None when the page has
   * no strokes. Only the job's own page can be rendered.
   */
  export function renderPage(note: string, page: string): Rendered | null;
  /**
   * Store text for a page, replacing what it had. The host checks the
   * signature again when it writes, after the export returns, and drops
   * text that went stale meanwhile.
   */
  export function setRecognizedText(
    note: string,
    page: string,
    signature: string,
    text: string
  ): void;
  /**
   * Whether this plugin is this device's active recognizer, so `prepare`
   * can skip a request whose result could not be stored.
   */
  export function isActiveRecognizer(): boolean;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
  /**
   * Text stored for a page.
   */
  export interface Recognized {
    text: string;
    /**
     * The stroke signature the text was read from.
     */
    signature: string;
    /**
     * The plugin that stored it.
     */
    plugin: string;
  }
  export interface Page {
    id: string;
    /**
     * Changes when the page's strokes move, appear or disappear.
     */
    signature: string;
    hasStrokes: boolean;
    recognized: Recognized | null;
  }
  export interface NotePages {
    /**
     * Visible pages in order.
     */
    pages: Array<Page>;
    /**
     * Whether this account may edit the note. Text for a shared note it
     * may not edit cannot be stored.
     */
    editable: boolean;
  }
  export interface Rendered {
    png: Uint8Array;
    /**
     * The signature of the strokes drawn. Store text under this one.
     */
    signature: string;
  }
  export type WriteError =
    | WriteErrorStale
    | WriteErrorNotActiveRecognizer
    | WriteErrorReadOnly
    | WriteErrorDenied
    | WriteErrorInvalid;
  /**
   * The page's strokes no longer match the signature.
   */
  export interface WriteErrorStale {
    tag: 'stale';
  }
  /**
   * Another plugin is this device's active recognizer.
   */
  export interface WriteErrorNotActiveRecognizer {
    tag: 'not-active-recognizer';
  }
  /**
   * A shared note this account may not edit.
   */
  export interface WriteErrorReadOnly {
    tag: 'read-only';
  }
  export interface WriteErrorDenied {
    tag: 'denied';
    val: string;
  }
  export interface WriteErrorInvalid {
    tag: 'invalid';
    val: string;
  }
}

declare module 'mindstream:plugin/jobs@0.1.0' {
  /**
   * Queue a job. The jobs a call queues are stored together when its
   * export returns without an error. When that would pass 10,000 jobs or
   * 16 MiB of payload for the plugin, failed jobs included, none are
   * stored and the export fails with `queue-full`; a note event is then
   * delivered again once the queue has room.
   */
  export function queue(job: Job): void;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
  export interface Job {
    /**
     * A job waiting under the same key is replaced. 1 to 512 bytes.
     */
    dedupeKey: string;
    /**
     * JSON, at most 16 KiB.
     */
    payload: string;
    /**
     * The names of the job's two exports.
     */
    prepare: string;
    continuation: string;
    /**
     * The note and ink page the job reads and writes. `ink.*` and
     * `note-data.*` calls in its exports reach only these. A page needs
     * its note.
     */
    note: string | null;
    page: string | null;
  }
}

declare module 'mindstream:plugin/markdown@0.1.0' {
  /**
   * Build a `---` delimited YAML frontmatter block from a JSON object.
   * Keys are written in sorted order. Strings are double-quoted and
   * escaped. Arrays become one `- item` line each. Deeper nesting is
   * written as JSON.
   */
  export function frontmatter(fieldsJson: string): string;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
}

declare module 'mindstream:plugin/native-tools@0.1.0' {
  /**
   * Whether the tool with this manifest id was found on this device.
   */
  export function available(toolId: string): boolean;
  /**
   * Run the tool and wait for it. Time spent waiting does not count
   * against the plugin's own `timeoutMs`, but the whole call stays under a
   * fixed ceiling.
   */
  export function run(toolId: string, options: RunOptions): RunOutput;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
  export interface RunOptions {
    /**
     * Passed to the binary as they are.
     */
    args: Array<string>;
    /**
     * Written to the process's stdin.
     */
    stdin: string | null;
    /**
     * Wall-clock cap. The host clamps it to 100..30000 ms and to what is
     * left of the call's budget.
     */
    timeoutMs: number | null;
    /**
     * Set for binary output such as a PDF. `stdout` is then empty and
     * the bytes come back base64-encoded in `stdout-base64`.
     */
    outputBase64: boolean;
  }
  export interface RunOutput {
    /**
     * Exit code, or none when a signal ended the process.
     */
    statusCode: number | null;
    /**
     * Standard output, decoded as UTF-8 with invalid bytes replaced.
     */
    stdout: string;
    stdoutBase64: string | null;
    /**
     * Standard error, decoded as UTF-8 with invalid bytes replaced.
     */
    stderr: string;
    timedOut: boolean;
  }
}

declare module 'mindstream:plugin/note-data@0.1.0' {
  /**
   * The value stored under `key`, or none.
   */
  export function get(note: string, key: string): string | null;
  /**
   * Every key the plugin keeps on the note, sorted.
   */
  export function keys(note: string): Array<string>;
  /**
   * Store `value`, which must be JSON, under `key`, a string of 1 to 512
   * bytes. A write that would take the plugin's data on the note past
   * 64 KiB, and make it larger, is refused as `invalid` and changes
   * nothing. A note in a shared folder this account may not edit is
   * `unavailable`.
   */
  export function set(note: string, key: string, value: string): void;
  /**
   * Remove `key`. Removing what is not there succeeds.
   */
  export { _delete as delete };
  function _delete(note: string, key: string): void;
  /**
   * The notes outside the trash whose value under `key` lies between
   * `first` and `last`, both JSON and inclusive, ordered by value, then
   * note id. `first == last` finds one value. Reaches any note, not only
   * the one a call is about, and needs only `noteData.read`.
   *
   * Only JSON strings of up to 255 bytes and numbers can be found; an
   * object, array, boolean, null or longer string is stored but never
   * found, and as `first` or `last` is `invalid`. Numbers order before
   * strings, numbers by value and strings by their UTF-8 bytes, so ISO
   * dates order by date. Notes in a folder another account shared with
   * this one are left out. The answer comes from a snapshot taken when
   * the call started, without this call's own writes.
   */
  export function find(key: string, first: string, last: string): Array<Found>;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
  /**
   * A note whose data under the key matched, and that value as JSON.
   */
  export interface Found {
    note: string;
    value: string;
  }
}

declare module 'mindstream:plugin/notes@0.1.0' {
  /**
   * Every note that is not in the trash.
   */
  export function all(): Array<NoteMeta>;
  /**
   * One note, or none when there is no such note.
   */
  export function get(id: string): NoteMeta | null;
  /**
   * The notes outside the trash that match `filter`, most recently
   * modified first, with their local days, so a plugin needs no clock call
   * per note.
   */
  export function query(filter: NoteQuery): Array<DatedNote>;
  /**
   * For each day in `days` with any, how many notes outside the trash were
   * created or last modified on it. A note counts once per day.
   */
  export function countByDay(days: DayRange): Array<DayCount>;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
  export type NoteMeta = import('mindstream:plugin/types@0.1.0').NoteMeta;
  /**
   * Where a query looks.
   */
  export type FolderScope = FolderScopeRoot | FolderScopeFolder;
  /**
   * Notes outside every folder.
   */
  export interface FolderScopeRoot {
    tag: 'root';
  }
  /**
   * Notes directly inside this folder, not its subfolders.
   */
  export interface FolderScopeFolder {
    tag: 'folder';
    val: string;
  }
  /**
   * Local days `first` through `last`, both `YYYY-MM-DD` and inclusive.
   */
  export interface DayRange {
    first: string;
    last: string;
  }
  /**
   * Filters a query applies together. An absent filter matches every note.
   */
  export interface NoteQuery {
    folder: FolderScope | null;
    /**
     * Notes created or last modified on a day in the range.
     */
    days: DayRange | null;
    /**
     * Notes titled exactly one of these.
     */
    titles: Array<string> | null;
    /**
     * At most this many notes.
     */
    limit: number | null;
  }
  /**
   * A note with the local days it was created and last modified.
   */
  export interface DatedNote {
    note: NoteMeta;
    /**
     * `YYYY-MM-DD` in the user's time zone.
     */
    createdDay: string;
    modifiedDay: string;
  }
  /**
   * How many notes were created or last modified on a local day.
   */
  export interface DayCount {
    /**
     * `YYYY-MM-DD`.
     */
    day: string;
    notes: number;
  }
}

declare module 'mindstream:plugin/runtime@0.1.0' {
  /**
   * Write one line to the app log, tagged with the plugin id. The host
   * truncates long lines and drops lines past a per-call cap.
   */
  export function log(level: LogLevel, message: string): void;
  /**
   * A fresh random version 4 UUID.
   */
  export function uuid(): string;
  /**
   * `len` bytes from the host's secure random source. At most 65536 per call.
   */
  export function randomBytes(len: number): Uint8Array;
  /**
   * Whether the user granted `permission`, spelled as in the manifest
   * (`notes.read`, `pluginStorage.write`, ...).
   */
  export function hasPermission(permission: string): boolean;
  /**
   * # Variants
   *
   * ## `"debug"`
   *
   * ## `"info"`
   *
   * ## `"warn"`
   *
   * ## `"error"`
   */
  export type LogLevel = 'debug' | 'info' | 'warn' | 'error';
}

declare module 'mindstream:plugin/storage@0.1.0' {
  /**
   * The file as text, or none when it does not exist. Invalid UTF-8 is
   * replaced, not refused.
   */
  export function read(path: string): string | null;
  /**
   * The entries of a directory, sorted by name. `""` is the root. A
   * directory that does not exist lists as empty.
   */
  export function list(path: string): Array<Entry>;
  /**
   * Write a file, creating parent directories.
   */
  export function write(path: string, contents: string): void;
  /**
   * Remove a file or a whole directory. Removing what is not there succeeds.
   */
  export { _delete as delete };
  function _delete(path: string): void;
  export type Error = import('mindstream:plugin/types@0.1.0').Error;
  export interface Entry {
    name: string;
    isDir: boolean;
    sizeBytes: number;
  }
}

declare module 'mindstream:plugin/types@0.1.0' {
  /**
   * Why a host call refused or failed.
   *
   * A plugin can catch any of these. Running out of time or being cancelled
   * is not an error value: the host stops the guest instead, so a plugin
   * cannot catch the deadline and keep going.
   */
  export type Error =
    | ErrorDenied
    | ErrorInvalid
    | ErrorUnavailable
    | ErrorFailed;
  /**
   * The user did not grant the permission this call needs. The payload
   * names it, e.g. `notes.read`.
   */
  export interface ErrorDenied {
    tag: 'denied';
    val: string;
  }
  /**
   * An argument was malformed or unsafe: a storage path that leaves the
   * plugin's directory, a tool the manifest does not declare, a value
   * over a size limit.
   */
  export interface ErrorInvalid {
    tag: 'invalid';
    val: string;
  }
  /**
   * The thing asked for does not exist on this device: no data
   * directory, or a native tool that is not installed (always the case
   * on mobile).
   */
  export interface ErrorUnavailable {
    tag: 'unavailable';
    val: string;
  }
  /**
   * The host tried and failed, for example an I/O error.
   */
  export interface ErrorFailed {
    tag: 'failed';
    val: string;
  }
  /**
   * Read-only metadata for one note. Never the body.
   */
  export interface NoteMeta {
    id: string;
    title: string;
    tags: Array<string>;
    /**
     * Editor kind: `markdown`, `kanban`, or a plugin-owned
     * `plugin.<plugin-id>.<kind>`.
     */
    kind: string;
    folderId: string | null;
    /**
     * Folder names from the root down, joined with ` / `.
     */
    folderPath: string;
    /**
     * RFC 3339.
     */
    created: string;
    /**
     * RFC 3339.
     */
    modified: string;
  }
}
