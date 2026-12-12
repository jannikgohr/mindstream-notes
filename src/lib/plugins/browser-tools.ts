/**
 * Native tools the browser stands in for. A browser cannot start programs, but
 * it can run the Typst compiler built to Wasm (`src-tauri/typst-wasm`), so the
 * Typst plugin's `native-tools.run("typst", ...)` works unchanged. Only the
 * arguments that plugin sends are understood.
 *
 * The compile runs synchronously inside the guest's host call, and nothing
 * can wait for another Worker there without cross-origin isolation. So the
 * compiler takes the run's deadline and traps itself once it has passed,
 * which reads here as a timed-out run, as a killed process does in the app.
 *
 * Runs in the plugin Worker. It must import nothing that touches the DOM,
 * Svelte or app state.
 */

/** `native-tools.run-options`, as jco lifts it. */
export interface ToolRunOptions {
  args: string[];
  stdin?: string;
  timeoutMs?: number;
  outputBase64: boolean;
}

/** `native-tools.run-output`, as jco lowers it. */
export interface ToolRunOutput {
  statusCode?: number;
  stdout: string;
  stdoutBase64?: string;
  stderr: string;
  timedOut: boolean;
}

export type ToolRunner = (options: ToolRunOptions) => ToolRunOutput;

/** What `src-tauri/typst-wasm` exports, through its wasm-bindgen glue. */
export interface TypstEngine {
  /** `deadline` is a `Date.now()` time; the compile traps once it passes. */
  compile(
    source: string,
    format: string,
    page: number | undefined,
    deadline: number | undefined
  ): { status: number; output: Uint8Array; stderr: string; free(): void };
}

/** Empty in a build made without `pnpm build:typst`. */
function typstDirectory(): string {
  return (import.meta.env.VITE_TYPST_COMPILER as string | undefined) ?? '';
}

/** Whether the browser can stand in for a tool with this binary name. */
export function browserProvidesTool(binaryName: string): boolean {
  return (
    binaryName === 'typst' &&
    typstDirectory() !== '' &&
    typeof WebAssembly === 'object'
  );
}

/** The parts of `typst compile` the plugin uses: stdin to stdout, one page. */
export function typstArgs(
  args: readonly string[]
): { format: string; page?: number } | string {
  if (args[0] !== 'compile') return `unsupported command '${args[0] ?? ''}'`;
  let format = 'pdf';
  let page: number | undefined;
  const files: string[] = [];
  for (let i = 1; i < args.length; i++) {
    const arg = args[i];
    if (arg === '--format' || arg === '-f') format = args[++i] ?? '';
    else if (arg === '--pages') {
      const value = args[++i] ?? '';
      if (!/^[1-9]\d*$/.test(value))
        return `unsupported page selection '${value}'`;
      page = Number(value);
    } else if (arg.startsWith('-') && arg !== '-')
      return `unsupported argument '${arg}'`;
    else files.push(arg);
  }
  if (files.length !== 2 || files.some((file) => file !== '-'))
    return 'only standard input and output are supported';
  if (!['pdf', 'png', 'svg'].includes(format))
    return `unsupported format '${format}'`;
  if (page !== undefined && format === 'pdf')
    return 'a page can be selected for png and svg only';
  return { format, page };
}

function base64(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000)
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(binary);
}

/**
 * A run of `typst` as the app's process runner reports one. A compile that
 * traps leaves `engine` unsafe to use again, and calls `broken`.
 */
export function runTypst(
  engine: TypstEngine,
  options: ToolRunOptions,
  broken: () => void = () => {}
): ToolRunOutput {
  const output = (
    statusCode: number | undefined,
    bytes: Uint8Array,
    stderr: string,
    timedOut = false
  ) =>
    options.outputBase64
      ? {
          statusCode,
          stdout: '',
          stdoutBase64: base64(bytes),
          stderr,
          timedOut
        }
      : {
          statusCode,
          stdout: new TextDecoder().decode(bytes),
          stderr,
          timedOut
        };
  const parsed = typstArgs(options.args);
  if (typeof parsed === 'string')
    return output(2, new Uint8Array(), `error: ${parsed}\n`);
  const deadline =
    options.timeoutMs === undefined
      ? undefined
      : Date.now() + options.timeoutMs;
  try {
    const compiled = engine.compile(
      options.stdin ?? '',
      parsed.format,
      parsed.page,
      deadline
    );
    try {
      // The compiler looks at the clock only now and then, so it can finish
      // late. Reading the result enters the compiler too.
      if (deadline !== undefined && Date.now() >= deadline)
        return output(undefined, new Uint8Array(), '', true);
      return output(compiled.status, compiled.output, compiled.stderr);
    } finally {
      compiled.free();
    }
  } catch (error) {
    broken();
    if (deadline !== undefined && Date.now() >= deadline)
      return output(undefined, new Uint8Array(), '', true);
    const message = error instanceof Error ? error.message : String(error);
    return output(
      undefined,
      new Uint8Array(),
      `error: the Typst compiler failed: ${message}\n`
    );
  }
}

let typst: Promise<TypstEngine | undefined> | undefined;
// A fresh module instance after a crash or a failed load: the module map
// keys on the fragment, and keeps a failed import as failed.
let instance = 0;

async function loadTypst(): Promise<TypstEngine> {
  const url = (file: string) =>
    new URL(typstDirectory() + file, self.location.origin).href;
  const glue = await import(
    /* @vite-ignore */ `${url('typst.js')}#${instance}`
  );
  await glue.default({ module_or_path: url('typst_bg.wasm') });
  return glue as TypstEngine;
}

/**
 * Load the tool once per Worker. A tool that fails to load, offline before
 * its first use for instance, is unavailable for this call and tried again
 * on the next. `crashed` hears of a run that left the compiler unusable.
 */
export async function loadBrowserTool(
  binaryName: string,
  crashed: () => void = () => {}
): Promise<ToolRunner | undefined> {
  if (!browserProvidesTool(binaryName)) return undefined;
  typst ??= loadTypst().catch((error) => {
    console.warn('[plugins] the Typst compiler did not load', error);
    typst = undefined;
    instance++;
    return undefined;
  });
  const engine = await typst;
  if (!engine) return undefined;
  return (options) =>
    runTypst(engine, options, () => {
      typst = undefined;
      instance++;
      crashed();
    });
}
