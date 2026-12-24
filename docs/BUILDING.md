# Building Mindstream Notes

Commit conventions, hooks and the test commands are in
[CONTRIBUTING.md](../CONTRIBUTING.md).

## Prerequisites

Every platform needs:

- **Node.js 22.11 or later** and **pnpm 10**. CI uses Node 22 and pnpm 10.
- **Rust 1.96 or later**, through [rustup](https://rustup.rs).
- `rustup target add wasm32-unknown-unknown`, which `cargo test` and the
  browser app need.
- The Tauri system dependencies for your OS, listed below.

The browser app also needs Clang with `lld` and wasm-bindgen at the version the
project pins. `pnpm dev`, `pnpm dev:qa` and `pnpm dev:demo` all build it, and
only `pnpm dev:fixtures` does without. CI builds the browser app on Linux only.

```sh
cargo install wasm-bindgen-cli --version 0.2.126 --locked
```

The desktop app does not need either.

Android builds need more, listed under [Android builds](#android-builds).

Then install the JavaScript dependencies, which also sets up the git hooks:

```sh
pnpm install
```

### Windows

- Microsoft C++ Build Tools with the **Desktop development with C++**
  workload. The standalone Build Tools installer is enough. It provides the
  MSVC linker that Rust's default Windows toolchain needs.
- The WebView2 runtime. Windows 11 and current Windows 10 have it. Otherwise
  install Microsoft's Evergreen bootstrapper.

### macOS

- The Xcode Command Line Tools: `xcode-select --install`.

The app runs on macOS 14 or later.

### Ubuntu and Debian

```sh
sudo apt-get update
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev \
  libsoup-3.0-dev \
  libgtk-3-dev \
  librsvg2-dev \
  libayatana-appindicator3-dev \
  libssl-dev \
  build-essential curl wget file
```

For the browser app, add `clang lld`.

The app keeps sign-in credentials in the OS keyring. A minimal or headless
install may have no Secret Service provider, so add one:
`sudo apt-get install gnome-keyring`, or run KeePassXC with Secret Service
turned on.

### Fedora

```sh
sudo dnf install \
  webkit2gtk4.1-devel \
  libsoup3-devel \
  gtk3-devel \
  librsvg2-devel \
  libappindicator-gtk3-devel \
  openssl-devel \
  curl wget file
sudo dnf group install "c-development"
```

For the browser app, add `clang lld`.

On a minimal install, add a Secret Service provider as on Ubuntu:
`sudo dnf install gnome-keyring`, or KeePassXC.

## Development

| Command             | Runs                                                                                                      |
| ------------------- | --------------------------------------------------------------------------------------------------------- |
| `pnpm tauri-dev`    | The desktop app.                                                                                          |
| `pnpm dev`          | The browser app on `http://localhost:1420/`. It builds the Wasm storage worker first.                     |
| `pnpm dev:fixtures` | The browser UI on sample data, on port 1421. No Wasm build, and changes are gone after a reload.          |
| `pnpm dev:qa`       | The browser app with a separate test vault, on port 1422. **Reset test data** starts it over from a seed. |
| `pnpm dev:demo`     | The web demo, on `http://localhost:1421/mindstream-notes/`.                                               |

Vite refuses a port that is taken. `pnpm dev` and `pnpm tauri-dev` both need
port 1420, and `pnpm dev:fixtures` and `pnpm dev:demo` both need 1421, so only
one of each pair can run at a time.

`pnpm tauri-dev` starts **Mindstream Notes Dev**, a separate app with its own
data folder and keyring entries, so it can run next to an installed release.
It registers no global shortcuts and has no autostart or updater. A build with
the `dev-environment` feature refuses to start without the dev config, so
launch it through `pnpm tauri-dev`.

How the desktop app runs its vaults in development, and how to launch an
isolated test build by hand, is in the
[architecture notes](internal/architecture.md#desktop-vault-runtime) and the
[real-app harness](internal/e2e/harness.md#running-a-test-build-by-hand).

### Query parameters

Two query parameters change what the browser UI shows. They work on the dev
server only, and the desktop app ignores them:

- `?windowControls` draws the desktop app's Minimize, Maximize and Close
  buttons. They do nothing in a browser. Use it for screenshots.
- `?mobile=1` shows the Android layout, `?mobile=ios` the iOS one.

### A sync server to develop against

`pnpm backend:test:up` builds and starts a disposable sync server with open
signup on `http://localhost:18080`. It needs Docker. On Linux the script runs
Docker through `sudo` unless you set `MINDSTREAM_DOCKER_NO_SUDO=1`. The first
start compiles the server and takes a few minutes.

- In the desktop app, enter `http://localhost:18080` as the **Server URL**.
- The browser app signs in only to the server that serves it. Start it with
  `MINDSTREAM_DEV_SERVER=http://127.0.0.1:18080 pnpm dev`, and Vite passes the
  server's API through.

`pnpm backend:test:down` stops the server and keeps its data.
`pnpm backend:test:reset` wipes the data and starts it again.

## Tests

The commands are in [CONTRIBUTING.md](../CONTRIBUTING.md#tests-and-coverage).
What each one needs beyond the prerequisites above:

- `pnpm test` needs nothing more.
- `cargo test` in `src-tauri` runs Node to build its test plugins, so run
  `pnpm install` first.
- The Playwright suites, `pnpm test:e2e` among them, need its browsers:
  `pnpm exec playwright install --with-deps`.
- `pnpm test:sqlite`, `pnpm test:qa` and `pnpm test:pwa` build the browser
  app's Wasm first, so they need its tools too.
- The real-app suites need `tauri-driver` and a platform WebDriver, and the
  two-client suites also the test server from `pnpm backend:test:up`. See
  [e2e-tests/README.md](../e2e-tests/README.md) and
  [the harness toolchain](internal/e2e/harness.md#toolchain).

## Desktop builds

```sh
pnpm tauri-build
```

It builds the frontend first, then the installers for your OS into
`src-tauri/target/release/bundle/`.

The release config makes signed updater files as well, so without the updater
key in `TAURI_SIGNING_PRIVATE_KEY` the build fails at the end. If the key has a
password, set `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` too. Or turn the updater
files off for a local build:

```sh
pnpm tauri-build --config '{"bundle":{"createUpdaterArtifacts":false}}'
```

CI gives Node 4 GB of heap for the frontend build. If yours runs out of memory,
do the same with `NODE_OPTIONS=--max-old-space-size=4096`.

A universal macOS app, as the release has, needs both Apple targets:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
pnpm tauri-build --target universal-apple-darwin
```

If the Linux AppImage step fails, try:

```sh
NO_STRIP=true ARCH=x86_64 pnpm tauri-build
```

## Android builds

On top of the shared prerequisites, Android needs:

- Java 17 or later. CI uses 17.
- The Android SDK with `platform-tools`, `platforms;android-36` and
  `build-tools;36.0.0`, and `ANDROID_HOME` pointing at it.
- The Android NDK, installed through the SDK manager. The Tauri CLI builds with
  the newest one in `$ANDROID_HOME/ndk`, whatever `NDK_HOME` says. The release
  workflow uses `ndk;30.0.16248370`.
- The Rust targets:
  `rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android`.

Gradle reads the release signing settings for every build, debug builds
included, and fails without them. Create
`src-tauri/gen/android/keystore.properties`, which git ignores:

```properties
keyAlias=<key alias>
password=<password>
storeFile=<absolute path to the .jks keystore>
```

Gradle uses `password` for both the keystore and the key, so they must match.
Any keystore works for a debug build, for example one made with
`keytool -genkeypair -keystore debug.jks -alias debug -keyalg RSA -validity 10000`.

Then build:

```sh
pnpm tauri android build --apk --aab
```

The release APK lands in
`src-tauri/gen/android/app/build/outputs/apk/universal/release/`. Other builds
land next to it, under `apk/`. Add `--debug` for a debug build, and
`--target aarch64` or another single ABI to build faster.
