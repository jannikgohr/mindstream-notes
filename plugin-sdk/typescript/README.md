# TypeScript plugin SDK

Builds Mindstream Notes plugins from TypeScript with Node.js 22.11 or later.
It bundles your code with esbuild and runs it in a QuickJS WebAssembly
component, so the same `plugin.wasm` runs on every platform.

[Writing plugins](../../docs/plugin-development.md) shows how to set up a
project, build, test, install and sign it. The
[runtime reference](../../docs/plugin-api.md) describes the functions the SDK
exports.

## Command line

`mindstream-plugin <command>`, run from the project folder. `package` and
`check` handle Wasm plugins only.

| Command                                                      | Does                                                                                                                                                                                  |
| ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `create <dir> [--id <id>] [--name <name>] [--sdk <spec>]`    | writes a new project. `--id` defaults to `com.example.<dir>` and `--name` to `<dir>`. Pass the SDK tarball's path as `--sdk` until the SDK is on npm                                  |
| `build [--source <file>] [--out <file>] [--minify] [--fast]` | bundles the code and builds the component. `--source` defaults to `src/main.ts`, `--out` to `dist/<entry>`. `--fast` uses a larger, faster QuickJS                                    |
| `package [--component <file>] [--out <dir>]`                 | copies the manifest, the component and the files the manifest names into `--out`, default `dist/package`. It misses the icons of sidebar and tab views, their actions and their nodes |
| `check [dir]`                                                | checks `dir`, default `dist/package`, for mistakes the app would refuse                                                                                                               |

## Package contents

| Import                           | Holds                                                                                 |
| -------------------------------- | ------------------------------------------------------------------------------------- |
| `@mindstream/plugin-sdk`         | `definePlugin`, the host calls, `HostError`, `batch`, `HostBatchError` and types      |
| `@mindstream/plugin-sdk/testing` | `loadPlugin`, which runs a built component against an in-memory app                   |
| `mindstream:plugin/<name>@0.1.0` | the raw WIT interfaces, for calls the SDK does not wrap yet, such as `jobs` and `ink` |
