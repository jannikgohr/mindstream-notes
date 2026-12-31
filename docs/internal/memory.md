# Memory footprint

The desktop app is a Rust host plus a WebView2 process tree, and almost all of
its resident memory belongs to the tree, not to us. This page records what the
floor is made of, how to measure it, and which knobs actually moved it — so the
next person does not have to rediscover that (say) shrinking a JS chunk by
100 kB is worth about 350 kB while turning off one Chromium process is worth
tens of megabytes.

## How to measure

Two harnesses, deliberately separate:

- **Whole app, real binary.** Launch a release build against a throwaway
  profile and sample the whole process tree. The number that matters is the
  sum of **private working sets** — that is what Windows' Task Manager reports
  on the Processes tab, and therefore the number a user quotes. Working set
  double-counts shared DLL pages across the five processes, so it reads ~4×
  higher and is only useful for comparisons against itself.
- **Renderer only, browser fallback.** `e2e-tests/perf/*.mjs` drive the SPA in
  headless Chromium against `vite preview`, which iterates in seconds instead
  of the ~5 minutes a release build takes:
  - `open-notes-bench.mjs` — marginal cost of each additional open note.
  - `open-close-leak.mjs` — whether opening and closing a note returns to
    baseline.
  - `heap-breakdown.mjs` — V8 heap snapshot aggregated by constructor.
  - `boot-payload.mjs` — every JS/CSS file the shell fetches to show one
    markdown note, with a guess at each chunk's owner.

  Two probes need the real binary instead, because neither Chromium nor a unit
  test can see WebView2's input pipeline or its visibility state — run both
  through the T3 harness (`pnpm test:e2e:app -- --spec <file>`):
  `e2e-tests/perf/settings-hover-latency.e2e.ts` and
  `e2e-tests/perf/hidden-visibility.e2e.ts`.

  **Do not run the e2e harness while a long measurement is in flight.** All
  WebView2 hosts sharing a user-data folder share one browser process, and
  `mindstream-notes.exe` and `mindstream-notes-e2e.exe` share
  `%LOCALAPPDATA%\com.jannikgohr.mindstream-notes\EBWebView`. Killing the
  harness tree takes the other app's webview down with it — which looks
  exactly like the app under measurement having exited on its own.

  Start the server first (`vite preview --port 1440 --outDir .output/build`);
  the scripts do not manage it.

## Where the floor comes from

On Windows 11 with WebView2 152.x, idle with an empty vault and one note, the
whole tree held about 127 MB private: renderer 52 MB, WebView2 browser 28 MB,
GPU process 27 MB, the Rust host 8 MB and small network, storage and crashpad
processes. Minimised or parked in the tray, it drops to 18–33 MB (below).

All of the Windows numbers on this page predate vault worker processes. A
release launch now runs a coordinator, which owns the tray and has no webview,
plus one worker per open vault that owns the window and its webview. On Linux
the coordinator holds about 19 MB private and a worker 43–48 MB, next to a
WebKit web process of 240–270 MB with no tabs open. The `e2e-data-dir` build
the app harness launches runs a single direct process, so it does not show
the coordinator, and its numbers are not a release build's.

## What moved it

### WebView2 process configuration

`app.windows[0].additionalBrowserArgs` in `src-tauri/tauri.conf.json`. JSON
takes no comments, so the reasoning lives here:

- `--in-process-gpu` is **not used**. It is the largest memory win by far (−13 MB private, −75 MB commit, one fewer
  process), but it costs roughly seven times the frame time: a mouse sweep
  down the settings rail on the real binary goes from a flat 6.1 ms per frame
  to a p50 of 42 ms with 60% of frames over 32 ms, and pointer-event delay
  from 4.6 ms to a p95 of 28 ms. That is the whole UI at ~24 fps to save
  13 MB. Running the GPU thread inside the browser process puts it on the UI
  thread this app already has contention on — the same thread the Typst
  preview stall was traced to. Do not re-add it.
- `--renderer-process-limit=1` — popout note windows are same-origin views of
  the same app, so let them share one renderer instead of paying a fresh
  ~50 MB each.
- `--disable-features=msWebOOUI,msPdfOOUI,Translate,OptimizationHints,MediaRouter,BackForwardCache`
  removes browser UI and navigation features this app does not use.

Not used for security: `NetworkServiceInProcess2` saves 10.8 MB by moving the
network service into the privileged browser process, which is not a reasonable
trade for this app. `msSmartScreenProtection`, `AudioServiceOutOfProcess`,
`--disable-background-networking` and `--disable-component-update` are out for
the same reason: they remove browser protections, suppress their update paths,
or move more parsing into the browser process.

Measured and rejected: `--disable-gpu-compositing` (worse on every axis),
`--disable-features=StorageServiceOutOfProcess`
(+5 MB — the process spawns anyway), `--js-flags=--lite-mode` (−5 MB, but it
turns off TurboFan, and ProseMirror plus Yjs are exactly the hot JS that needs
it), `--js-flags=--optimize-for-size` (inside noise).

### Telling the webview it is off screen, and letting it shrink

The app closes to the tray rather than quitting, and supports starting there,
so "running but invisible" is a state it spends real hours in. Two things
keep that cheap.

**The page has to be told it is hidden.** `Window::hide()` — what close-to-tray
calls — and minimising both hide the OS window, but neither touches
`ICoreWebView2Controller::IsVisible`; wry only sets that from the
webview-level show/hide. Without it, `document.visibilityState` stays
`"visible"`, Chromium keeps timers at full rate and compositing alive, and
every page the memory trim below releases faults straight back in.
`webview_memory.rs` sets `IsVisible` from the window's actual state, which is asserted in both directions (plus that the restored window
still paints) by `e2e-tests/perf/hidden-visibility.e2e.ts`.

`$lib/editor/suspend-flush` relies on this: it flushes the 800 ms save
debounce on `visibilitychange → hidden`, so closing to the tray mid-edit saves
the last edit.

**The memory level.** `ICoreWebView2_19::SetMemoryUsageTargetLevel(LOW)` is
the switch Microsoft ships for a hidden webview, and it is what produces the
immediate drop:

| minimised to the taskbar | normal   | LOW     |
| ------------------------ | -------- | ------- |
| private working set      | 103.0 MB | 20.1 MB |
| working set              | ~370 MB  | 89 MB   |
| commit charge            | ~180 MB  | 168 MB  |

Sampled every five minutes over an hour, private working
set for the whole tree, starting from 116.3 MB on screen:

| t   | total    | renderer |
| --- | -------- | -------- |
| 0m  | 112.1 MB | 48.7 MB  |
| 6m  | 59.4 MB  | 31.0 MB  |
| 31m | 59.6 MB  | 30.9 MB  |
| 41m | 29.8 MB  | 9.1 MB   |
| 51m | 20.7 MB  | 2.0 MB   |
| 66m | 20.1 MB  | 1.9 MB   |

The renderer's cumulative CPU does not move across the whole hour, so the page
really is idle. The step down after ~35
minutes is Windows reclaiming pages that nothing has touched since the trim.

Read that honestly: **this is mostly paging out, not freeing.** Commit charge
barely moves, so the app still owns the address space; what it gives back is
physical RAM, which is the thing another application can actually use and the
number Task Manager shows. Restoring the window faults back only what gets
touched, so a restored window settles around 60 MB rather than the 115 MB it
started at.

The webview is not discarded or reloaded — the renderer keeps the same PID
across a hide/restore cycle, so nothing in the editor is lost.

Dropping to LOW is deferred by 20 seconds; backgrounding the page is not,
because that costs nothing to undo. Undoing LOW does cost page faults on the
way back, so a window parked in the tray should pay it and a
minimise-and-restore ten seconds later should not.

Only the `main` window is managed. Popout note windows get their own webview
and are short-lived, so they are left alone.

### Mounting editors only when their tab is first shown

A restored layout creates every dock panel at startup, and dockview's default
renderer only detaches a background tab's element, so a mounted editor keeps
its Y.Doc, awareness timer and sync listener alive. On the Linux release build
with 1,500 notes, twelve restored tabs that all mount their editors cost about
280 MB in the web process, and hiding the window gives back only about 70 MB.

`mountWhenFirstVisible` (`src/lib/desktop/mount-when-visible.ts`) mounts a
panel's editor the first time dockview shows it. Dockview reports a new panel
as visible until its group has placed it, and a restore activates panels in
turn, so visibility is only read after the current synchronous work.

Visited tabs don't all stay mounted: `panel-lifecycle.ts` keeps the visible
ones and the two most recently hidden, and unmounts older hidden tabs unless
they are in a live room or still saving. Each editor hands its undo history to
`retained-undo` first and takes it back on remount. The header of
`$lib/editor/retained-undo.ts` has the rules, which `undo-rules.test.ts` runs
for every kind: a history comes back while the stored note holds all the
editor had, so a sync that added to the note leaves it, and a note replaced
meanwhile (a conversion, a Can-view downgrade) opens with none. A text editor
drops the steps on whole lines or top-level blocks that changed elsewhere or
read like one that did, and the older ones (`undo-overlap.ts`). Handwriting
drops all of them at any change from elsewhere. The kept histories are at most
16 million characters together, and the oldest go first. Folio's history can't
be saved, because yrs links text an undo brought back to its original in
memory only, so a Folio tab parks its whole core instead
(`$lib/editor/folio/parked-cores.ts`, at most eight). Excalidraw gives no
access to its history, so a drawing loses it. Dockview takes a hidden tab's
content out of the page, which resets its scroll, so `desktop/note-scroll.ts`
scrolls a tab back whenever it is shown or remounted. The PDF viewer does this
itself (`pdf/viewer-zoom.ts`), because its pages change size with the width of
the pane. What a tab needs after an unmount is in its `layout/tab-memory.ts`
entry, which lasts as long as the tab and isn't stored. A remounted Folio note
scrolls itself back to the block that was at the top
(`editor/folio/scroll-anchor.ts`), because a new CodeMirror view only
estimates the heights of lines it hasn't drawn.

### Keeping a hidden window idle

What makes a parked window's footprint unstable is anything that wakes it. On
Windows a wake faults trimmed pages back in, and on every platform it adds
garbage. The largest is scheduled sync: every 30 seconds while signed in,
`sync-completed` would make the page reload the whole note tree into reactive
state and re-run the PDF search-index sweep. With 1,500 notes on Linux that is
~120 ms of CPU and a 6–30 MB swing in the web process per tick.

`deferWhileHidden` (`src/lib/defer-while-hidden.ts`) holds work that only keeps
the UI current while `document.visibilityState` is hidden, and runs it once
when the page is shown again. The tree refresh, the PDF sweep and the PDF
viewer's signature refresh use it; the sync itself still runs in Rust. With
it, the same hidden window stays within 1 MB across three minutes of ticks.
Use it for any new listener that only refreshes what the user would see.

When a sync ends, a visible window reloads the tree only if `sync-completed`
says `tree_changed`. Rust compares a hash of the tree snapshot with the one the
last successful sync saw, because the report's counts miss changes such as a
shared folder's discarded edits, and a sync can change the tree and then
fail. A hidden `CollabProvider` sends no presence: it tells the room its
cursor is gone and re-announces it when shown. Awareness would otherwise renew
it every 15 seconds for each open shared note.

### Unloading a window hidden for long

An idle WebKitGTK page holds about 250 MB however little it shows, and 400 MB
after some ink and editing, so no amount of trimming inside it gets a tray app
under 100 MB. A main window hidden to the tray for 15 minutes, with no popout
open (or 15 minutes after the last one closed), is therefore saved and destroyed (`worker_shutdown::unload_main_window`,
timed from `webview_memory.rs`). The worker keeps the Rust sync and the change
feed running; live Yjs collaboration lives in the page and stops with it.
`tray::focus_main_window` builds the window again for anything that asks for
it: the tray, a second launch, a shortcut, an invite link.

Measured on Linux, 1,500 notes, 12 tabs, private memory of the whole tree:

| state                      | coordinator | worker | WebKit |  total |
| -------------------------- | ----------: | -----: | -----: | -----: |
| hidden, after some editing |       20 MB |  57 MB | 411 MB | 490 MB |
| unloaded                   |       20 MB |  39 MB |   8 MB |  68 MB |

The worker drops below its visible size because it calls `malloc_trim` after
the destroy; without it, glibc kept ~30 MB of the freed page and the total sat
at ~100 MB. WebKit's network process stays (8 MB) and is not worth chasing.

Traps:

- Tauri raises `ExitRequested` when the last window goes. A worker answers that
  by quitting the whole app, so it must not while unloaded (`lib.rs`).
- A full quit while unloaded has no window to save; `Book::begin` accepts the
  empty set only then.
- The rebuilt page loads before its listeners exist. A note made from the tray
  or a shortcut waits in `tray::CreatedNotes` until the window takes it.
- Undo history survives through `$lib/editor/retained-undo`: before the
  destroy each editor hands its history to Rust (in memory only), and a tab
  takes it back when it mounts. Yjs undo needs the deleted content the stored
  note has collected, so `yjs-undo-snapshot` carries the editor's document too.
  Folio's parked cores go with the page, so a Folio note loses its undo here
  and on a browser reload.

### A browser tab

The browser leaves a tab's memory to Chrome. Measured on Linux Chromium with
1,500 notes and the same 12 tabs, the tab's renderer (with the SQLite worker)
holds 129 MB restored with one tab shown, 196 MB after every tab was shown
once and 186 MB hidden. The app's JS stays idle while hidden. Energy Saver's
freezing frees nothing and rarely applies: it only freezes CPU-heavy tabs, and
never one the user has edited. Memory Saver's discard frees the whole
renderer, and the tab reloads with `document.wasDiscarded` in under a second.

What a discard would lose, and how it is kept:

- Edits inside the save debounce: `suspend-flush` saves on hide, and a tab is
  always hidden before it is discarded.
- Undo history: `retained-undo` writes every editor's history to
  sessionStorage each time the tab hides, and the reload takes it back, as the
  desktop does across an unload. A reload the user starts keeps it too.

A second tab is refused the vault lock but queues for it, and reloads once
the owner closes (`reloadWhenVaultFree` in `$lib/browser/vault.ts`). The
queued request also stops Chrome freezing the owner. A frozen owner would
otherwise hold the lock with nothing to make Chrome wake it.

### Not holding spellcheck dictionaries the user is not using

Hunspell tables are by far the largest thing the Rust process holds, and the
cost is wildly uneven by language — measured as private working set, with the
process at 0.8 MB before any load:

| resident                    | cost     |
| --------------------------- | -------- |
| `en_US` (551 kB pair)       | ~2.1 MB  |
| `de_DE_frami` (4.4 MB pair) | ~18.9 MB |

Three things keep them from staying resident:

- **Idle eviction.** Dropped after three idle minutes
  (`src-tauri/src/spellcheck/mod.rs`), reloaded in ~50 ms on a blocking thread
  when checking resumes.
- **Not running a shadowed checker at all.** When a plugin such as
  LanguageTool owns spelling, `bus.ts` runs the built-in dictionary only over
  the segments the owner left unanswered, which in the healthy case is none of
  them. Running it anyway would cost an IPC round trip per keystroke and pull
  the tables back in. The offline fallback is unchanged: if the owner fails, or
  hangs past the grace, the dictionary is asked and answers.
- **Explicit release.** When the built-in checker is switched off, every
  language is deselected, or a plugin takes spelling over, the frontend calls
  `spellcheck_release_dictionaries` rather than leaving ~19 MB resident for up
  to three minutes waiting on the sweep.

### Interaction latency

`e2e-tests/perf/settings-hover-latency.e2e.ts` drives a real WebDriver mouse
sweep down the settings rail and records both frame intervals and how long
pointer events sit before JS sees them. Reach for it before assuming a memory
change caused a responsiveness one; it is how the `--in-process-gpu` cost
above was found.

`MINDSTREAM_E2E_SKIP_BUILD=1` skips preflight's binary _copy_ as well as its
build, so the T3 harness will happily run a stale `mindstream-notes-e2e.exe`
and report green. When using that flag to iterate, copy
`mindstream-notes.exe` over it yourself first.

## What is not worth chasing

- **A leak.** Twelve open/close cycles on the same note settle ~2.7 MB above
  the first open and stop climbing; DOM node count returns exactly to baseline.
- **Shaving JS.** Worth knowing the exchange rate: V8 keeps each loaded script
  both as an external source string and as bytecode, so 1 MB of shipped JS is
  ~3.5 MB of heap. But the 3.3 MB boot payload is ~1.5 MB of Milkdown/Crepe
  (which statically imports KaTeX, Vue, DOMPurify and CodeMirror from one
  barrel module, so feature flags cannot tree-shake it), 340 kB of dockview and
  286 kB of CSS. There is no large removable piece left, only upstream bloat.
