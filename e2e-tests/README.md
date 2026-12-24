# Running the end-to-end tests

The browser suite runs by default. CI also builds the packaged Linux app and
runs native tests: single-client tests on ready code PRs, collaboration tests
when the change filter selects them. A manual Test workflow run or the
`ci:app-e2e` PR label enables all suites.

| Suite                  | Command                   | Needs                             |
| ---------------------- | ------------------------- | --------------------------------- |
| `browser/` (T2)        | `pnpm test:e2e`           | Node only                         |
| `backend/` (health)    | `pnpm test:e2e:backend`   | the test backend stack up         |
| `app/` single (T3)     | `pnpm test:e2e:app`       | the `tauri-driver` toolchain      |
| `app/` two-client (T4) | `pnpm test:e2e:app:multi` | the toolchain **+** backend stack |
| `sync-lab/` (manual)   | `pnpm test:sync-lab`      | the toolchain **+** backend stack |
| `sqlite/`              | `pnpm test:sqlite`        | the Wasm toolchain                |
| `qa/`                  | `pnpm test:qa`            | the Wasm toolchain                |
| `demo/`                | `pnpm test:demo`          | a `pnpm build:demo` build         |
| `pwa/`                 | `pnpm test:pwa`           | the Wasm toolchain                |

`sqlite/` and `qa/` test the browser build's real SQLite storage, and `pwa/`
its service worker: install, offline start, and a second build taking over.
They run in the `browser-sqlite.yml` workflow. `demo/` tests the GitHub Pages
build under its subpath. See
[browser support](../docs/internal/browser-support.md) for all four. `perf/`
holds the benchmarks below.

## Prerequisites

- **Browser suite (T2):** `pnpm install` — nothing else.
- **Real-app suites (T3/T4):** also the app-build toolchain (Rust + your OS's
  Tauri system deps — [docs/BUILDING.md](../docs/BUILDING.md)) **and** the
  `tauri-driver` toolchain
  ([docs/internal/e2e/harness.md](../docs/internal/e2e/harness.md#toolchain)). T3/T4 build the
  packaged binary, so the full app toolchain is required, not just Node.
- **T4 only:** a running Docker backend stack
  ([docs/internal/e2e/backend-stack.md](../docs/internal/e2e/backend-stack.md)).

## Browser suite (T2) — the default

Playwright driving the SvelteKit SPA in browser-fallback mode (an in-memory
mock store backs every IPC call). No native app, no backend.

```sh
pnpm test:e2e          # headless
pnpm test:e2e:ui       # interactive Playwright runner
pnpm test:e2e:dialogs  # importer lifecycle in Chromium and WebKit, no retries
```

Dialog tests use production assets. They cover configuration focus, keyboard trapping, failure/retry,
Stop, immediate completion, and automatic return to Settings. Native IPC is
stubbed in these browser tests; the packaged-app suite verifies real data.
See [Bits UI maintenance](../docs/internal/bits-ui.md) before changing the dialog library
or custom autofocus behavior.

## Backend health (T4 prerequisite)

Bring up the disposable stack, then run the probe suite. The stack is a
precondition: if it isn't answering, the run fails up front rather than skipping.

```sh
pnpm backend:test:up                                    # stack on :18080
pnpm test:e2e:backend
pnpm backend:test:down                                  # tear down when done
```

The rate-limit specs stay opt-in behind `MINDSTREAM_E2E_EDGE_LIMITS=1` — they
drain the auth bucket for every suite sharing the stack.

See [docs/internal/e2e/backend-stack.md](../docs/internal/e2e/backend-stack.md).

## Real-app suite (T3, single client)

Drives the **packaged Tauri binary** over WebDriver. Needs the one-time
toolchain in [docs/internal/e2e/harness.md](../docs/internal/e2e/harness.md#toolchain).

```sh
pnpm test:e2e:app
```

The binary is built with `--features e2e-data-dir` first; set
`MINDSTREAM_E2E_SKIP_BUILD=1` to reuse an existing build while iterating.

## Real-app collaboration (T4, two clients)

Two app instances plus the backend stack. Bring the stack up first — the specs
default to it at `http://localhost:18080` and fail fast if it isn't answering:

```sh
pnpm backend:test:up
pnpm test:e2e:app:multi

# The owner-second-device variant (three app instances):
pnpm test:e2e:app:multi:a2
```

Set `MINDSTREAM_E2E_BACKEND_URL` only to point at a different stack. If T4 specs
start timing out or behaving oddly, reset the stack (`pnpm backend:test:reset`)
— accumulated data slows sync enough to mimic real bugs.

The two-client harness and the full env-flag reference are in
[docs/internal/e2e/harness.md](../docs/internal/e2e/harness.md).

## Multi-device sync lab (manual)

Starts real app instances as devices of one or two accounts against the
backend stack, cuts their connections, restarts them and signs them out and
in. Each scenario then reads every device's database and checks that each
note is there once, in the right place, with every device's edits, that its
images decode, and that nothing is left unsent, queued or held. The scenarios
cover moves between spaces made offline on several devices, member edits to
notes the owner moved or deleted, delete and recovery, a delete against a
folder move, sign-out, sharing during a sync and every note kind. Expected results follow
[Sync & sharing](../docs/internal/limitations.md#sync--sharing). Where that
section accepts a limitation, the scenario expects the documented result.

Run it by hand before a release, and before a pull request that changes a
documented sync rule merges. It is not part of CI: a full run takes about 35
minutes and starts up to three apps at a time.

You need the packaged e2e binary (`pnpm test:e2e:app:build`), the
`tauri-driver` toolchain and the backend stack (`pnpm backend:test:up`).
Without a `DISPLAY`, each scenario runs under `xvfb-run`.

```sh
pnpm test:sync-lab                  # every scenario, one after another
pnpm test:sync-lab member carry     # those whose file name contains a word
```

`SYNC_LAB_APP` points at another binary, `SYNC_LAB_BACKEND` at another
stack (default `http://localhost:18080`). A run takes 50 ports from 5300, or
from 5400 and so on when some of those are taken. `SYNC_LAB_PORT_BASE` names
the first port instead. A run that was killed outright leaves its apps and
drivers running, and the next run names the ports they hold and skips them.
Give two labs you start at the same moment a base each.

A failing scenario prints its problems, then each device's notes and
folders, one per line. `S:/SL G` is folder G in a shared space and `/` the
vault root. Text markers name who wrote what: `SEED-K` is note K's first
line, `A1-K` an edit on device a1, `M-K` one on the member's device m. The
run's directory stays in the system temp directory, with each device's
profile, its driver log (the app's own output) and `scenario.log` (every
sync report). Run a failing scenario again on its own before you call it a
bug, and check the limitations doc first.

## Backend benchmark

Replays the app's sync and live-collab traffic against a running stack and
reports wall time, request count and bytes for each scenario. Nothing passes or
fails. It produces numbers for comparing servers or changes.

```sh
pnpm backend:test:up
pnpm bench:backend                 # about a minute
pnpm bench:backend --scale full    # 1000-note pushes, 8 MiB assets
pnpm bench:backend --label new --url http://localhost:9000 \
  --compare .output/bench/backend/etebase.json
```

Results are saved to `.output/bench/backend/<label>.json`. It speaks the
Etebase protocol, so it runs unchanged against any server that serves it. The
header of [perf/backend-bench/run.mjs](perf/backend-bench/run.mjs) lists the
flags and what the numbers do and don't cover.

## Large-vault benchmark

Imports a vault built from Simple English Wikipedia into the browser build and
times what grows with the vault: the import, cold starts with it, search,
opening a note, and both graph views, with frame times while the graph moves
and after it settles, and the browser's memory.

```sh
pnpm bench:vault                         # 20,000 articles, builds the app first
pnpm bench:vault --small --skip-build    # the 28-note vault in perf/fixtures
pnpm bench:vault --articles 2000 --skip-build --url http://localhost:1420/
pnpm bench:vault --json out.json --profile graph.cpuprofile --headed
```

[perf/wikipedia/make-vault.mjs](perf/wikipedia/make-vault.mjs) downloads only
as much of the dump as the article count needs and caches the vault under
`~/.cache/mindstream-perf`. Run headless on a machine without a GPU, Chromium
rasterises the canvas in software, so graph frame times there say more about
the machine than the app; `--profile` separates the app's own time from it,
and `--headed` uses the GPU where there is one. Memory (PSS) is only read on
Linux.

[perf/competitors](perf/competitors/README.md) runs Obsidian, Joplin and
Logseq through the same steps on the same vaults.

## Start-time benchmark

Times how long the app takes to show its file tree, cold and warm, with an
empty vault (the starter notes), the 28-note vault in `perf/fixtures` and the
Wikipedia vault above. The time comes from the `mindstream:tree-shown`
performance mark, which the file tree sets on its first frame with the
vault's notes.

```sh
pnpm bench:startup                                  # web app, builds it first
pnpm bench:startup --vaults empty,small --runs 3 --skip-build
pnpm bench:startup --latency 50 --kbps 1250 --h2    # about 10 Mbit/s behind HTTPS
xvfb-run -a pnpm bench:startup --target native      # desktop app, Linux
pnpm bench:startup --target native --drop-caches    # cold from disk, needs sudo -n
```

The web target serves `pnpm build:browser` the way the sync server does and
reports a first visit, a cold load (the vault kept, the browser's caches and
service worker gone) and a warm load (served by the service worker). The
native target builds the desktop app with the shipped release profile and the
e2e test seams, runs it through `tauri-driver` with a data directory of its
own and reports a first launch, a cold launch and a warm launch. It is meant
to run on Windows too, where `tauri-driver` drives msedgedriver, but has only
been run on Linux so far. The header of
[perf/startup/bench.ts](perf/startup/bench.ts) says exactly what each number
covers. `--json` writes every sample.

## Going deeper

- **The tiers and when to use each** — [docs/internal/e2e/strategy.md](../docs/internal/e2e/strategy.md)
- **The flows, and which spec covers each** — [docs/internal/e2e/flows.md](../docs/internal/e2e/flows.md)
- **Toolchain, env flags, seams and gotchas** — [docs/internal/e2e/harness.md](../docs/internal/e2e/harness.md)
- **By-design behaviours these tests pin down** — [docs/internal/limitations.md](../docs/internal/limitations.md)
