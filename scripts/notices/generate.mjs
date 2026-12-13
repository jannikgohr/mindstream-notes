// Writes and checks the licence notices the builds carry:
//
//   static/THIRD-PARTY-NOTICES.txt           the apps, the web app, the demo
//   backend/server/THIRD-PARTY-NOTICES.txt   the sync server's image
//
//   node scripts/notices/generate.mjs crates [app|server]
//   node scripts/notices/generate.mjs write [app|server]
//   node scripts/notices/generate.mjs check [app|server]
//
// `crates` runs cargo-about and leaves what it found in .output/notices. A
// production build (`pnpm build`) leaves the npm packages it bundled there
// too. `write` and `check` read both and refuse when a lockfile changed
// since. See CONTRIBUTING.md.
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync
} from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { inflateSync } from 'node:zlib';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const OUT = join(ROOT, '.output/notices');
const UPSTREAM = join(ROOT, 'scripts/notices/upstream');

// Written by bundled-packages.mjs, which a production build runs.
const BUNDLED_PACKAGES = '.output/notices/web-packages.json';

const FILES = {
  app: 'static/THIRD-PARTY-NOTICES.txt',
  server: 'backend/server/THIRD-PARTY-NOTICES.txt'
};

// The licences a crate or package may be used under. cargo-about takes the
// first of these that a crate offers. Anything else, or a licence a tool
// cannot read, fails `crates` and `check`.
const ACCEPTED = [
  'MIT',
  'Apache-2.0',
  'Apache-2.0 WITH LLVM-exception',
  'BSD-2-Clause',
  'BSD-3-Clause',
  'ISC',
  '0BSD',
  'Zlib',
  'Unicode-3.0',
  'CC0-1.0',
  'CDLA-Permissive-2.0',
  'bzip2-1.0.6',
  'BlueOak-1.0.0',
  // Weak copyleft: whoever gets a build must be able to get the source of
  // the files under it.
  'MPL-2.0'
];

// npm packages whose package.json gives no SPDX licence, with the licence
// their own licence file states. Keyed by version, so an update asks again.
const CLARIFIED = {
  'khroma@2.1.0': 'MIT',
  'svelte-toolbelt@0.10.6': 'MIT',
  'png-js@2.0.0': 'MIT',
  // Its licence file waives every right and links CC0 1.0.
  'js-priority-queue@0.1.5': 'CC0-1.0'
};

const DESKTOP = [
  'x86_64-unknown-linux-gnu',
  'x86_64-pc-windows-msvc',
  'aarch64-apple-darwin',
  'x86_64-apple-darwin'
];
const ANDROID = [
  'aarch64-linux-android',
  'armv7-linux-androideabi',
  'i686-linux-android',
  'x86_64-linux-android'
];
const WASM = ['wasm32-unknown-unknown'];

/** What each notices file lists from cargo-about, one run per build. */
const CRATES = {
  app: [
    {
      title: 'The desktop and Android apps',
      manifest: 'src-tauri/Cargo.toml',
      targets: [...DESKTOP, ...ANDROID]
    },
    {
      title: "The web app's storage engine, as WebAssembly [web]",
      manifest: 'src-tauri/browser-wasm/Cargo.toml',
      targets: WASM
    },
    {
      title: 'The Typst compiler, as WebAssembly [web]',
      manifest: 'src-tauri/typst-wasm/Cargo.toml',
      targets: WASM
    },
    {
      title: 'The bundled plugins, as WebAssembly [all]',
      manifest: 'plugin-sdk/bundled/Cargo.toml',
      workspace: true,
      targets: WASM
    }
  ],
  server: [
    {
      title: 'The sync server',
      manifest: 'backend/server/Cargo.toml',
      targets: ['x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu']
    }
  ]
};

const LOCKFILES = {
  app: ['src-tauri/Cargo.lock', 'plugin-sdk/bundled/Cargo.lock'],
  server: ['backend/server/Cargo.lock']
};

// The parts sections 1 and 2 describe by hand, at the versions they were
// checked at. When the builds carry another version, `check` fails: read the
// entry again, refresh what upstream/ holds for it, then update the version.
const PINNED = {
  npm: {
    '@excalidraw/excalidraw': ['0.18.1'],
    katex: ['0.16.47', '0.18.4'],
    pdfmake: ['0.3.12'],
    '@pdf-lib/standard-fonts': ['1.0.0'],
    pica: ['7.1.1']
  },
  crates: {
    typst: ['0.15.1'],
    'typst-assets': ['0.15.1'],
    hayagriva: ['0.10.1'],
    hypher: ['0.1.8'],
    icu_segmenter_data: ['2.2.0'],
    'sqlite-wasm-rs': ['0.5.5']
  }
};

// Crates that compile in C code from another project, under that project's
// licence, which cargo-about does not see: its licence file, and the
// copyright lines of the C sources. A crate update that moves them fails
// `crates`.
const VENDORED = {
  'libdbus-sys': {
    path: 'vendor/dbus/COPYING',
    sources: 'vendor/dbus/dbus',
    what: 'the D-Bus library, compiled into the Linux app',
    licence: 'AFL-2.1 OR GPL-2.0-or-later'
  },
  'zstd-sys': {
    path: 'zstd/LICENSE',
    sources: 'zstd/lib',
    what: 'the Zstandard library',
    licence: 'BSD-3-Clause'
  }
};

// npm packages the app imports as a prebuilt bundle, which carries libraries
// the bundle plugin cannot see: its dependencies, the packages its source
// map names, and the copies in its own `copies` folder. Their licences come
// from the copies installed here, or from upstream/ for those that are not
// installed. `headers` names files whose leading comment gives a notice the
// package's licence file does not.
const PREBUILT = {
  pdfmake: {
    map: 'build/pdfmake.js.map',
    copies: 'src/3rd-party',
    headers: {
      brotli: { file: 'dec/decode.js', licence: 'MIT AND Apache-2.0' }
    },
    notInstalled: {
      // The version the bundle names.
      'core-js': { version: '3.50.0', licence: 'MIT' },
      'expose-loader': { version: '5.0.1', licence: 'MIT' },
      'file-saver': { version: '2.0.5', licence: 'MIT' }
    }
  }
};

// NOTICE files the hand-written sections already quote in full.
const QUOTED_NOTICES = ['typst-assets'];

class Refusal extends Error {}

function hash(paths) {
  return Object.fromEntries(
    paths.map((path) => [
      path,
      createHash('sha256')
        .update(readFileSync(join(ROOT, path)))
        .digest('hex')
    ])
  );
}

/** @param {string[]} args */
function run(command, args) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, {
      cwd: ROOT,
      stdio: ['ignore', 'pipe', 'pipe']
    });
    const out = [];
    const err = [];
    child.stdout.on('data', (chunk) => out.push(chunk));
    child.stderr.on('data', (chunk) => err.push(chunk));
    child.on('error', reject);
    child.on('close', (code) =>
      code === 0
        ? resolve(Buffer.concat(out).toString('utf8'))
        : reject(
            new Refusal(
              `${command} ${args.join(' ')} failed:\n${Buffer.concat(err)}`
            )
          )
    );
  });
}

function noticeOf(dir) {
  const name = readdirSync(dir).find((file) =>
    /^NOTICE(\.(md|txt))?$/i.test(file)
  );
  return name ? readFileSync(join(dir, name), 'utf8') : null;
}

function vendoredText(krate) {
  const vendored = VENDORED[krate.name];
  if (!vendored) return null;
  const path = join(dirname(krate.manifest_path), vendored.path);
  if (!existsSync(path)) {
    throw new Refusal(
      `${krate.name} ${krate.version} has no ${vendored.path}. Find the licence of the C code it compiles in and update VENDORED in scripts/notices/generate.mjs.`
    );
  }
  return `${readFileSync(path, 'utf8').replace(/\n+$/, '')}\n\nThe copyright lines in its source files:\n\n${copyrightLines(join(dirname(krate.manifest_path), vendored.sources)).join('\n')}`;
}

function copyrightLines(dir) {
  const found = new Set();
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      for (const line of copyrightLines(path)) found.add(line);
    } else if (/\.(c|h)$/.test(entry.name)) {
      for (const line of lines(readFileSync(path, 'latin1'))) {
        const match = line.match(/^[\s/*#]*(Copyright\b.*?)[\s*/]*$/);
        if (match) found.add(match[1]);
      }
    }
  }
  return [...found].sort();
}

/** The leading comment of a source file. */
function leadingComment(path) {
  const match = readFileSync(path, 'utf8').match(/^\s*\/\*[\s\S]*?\*\//);
  return match ? match[0].trim() : null;
}

/** Ours, not a dependency: a path crate outside a vendor/ folder. */
function own(krate) {
  return (
    krate.source === null &&
    !relative(ROOT, krate.manifest_path).split(sep).includes('vendor')
  );
}

/** The parts of cargo-about's report the notices use. */
function summarize(report) {
  const licences = new Map();
  const texts = [];
  for (const licence of report.licenses) {
    const users = licence.used_by
      .map((use) => use.crate)
      .filter((krate) => !own(krate));
    for (const krate of users) {
      const key = `${krate.name} ${krate.version}`;
      licences.set(key, [...(licences.get(key) ?? []), licence.id]);
    }
    if (users.length > 0) {
      texts.push({
        id: licence.id,
        text: licence.text,
        users: users.map((krate) => `${krate.name} ${krate.version}`)
      });
    }
  }
  const crates = report.crates
    .map((entry) => entry.package)
    .filter((krate) => !own(krate))
    .map((krate) => ({
      name: krate.name,
      version: krate.version,
      licences: [...new Set(licences.get(`${krate.name} ${krate.version}`))],
      notice: noticeOf(dirname(krate.manifest_path)),
      vendored: vendoredText(krate)
    }));
  return { crates, texts };
}

async function collectCrates(file) {
  mkdirSync(OUT, { recursive: true });
  const config = join(OUT, 'about.toml');
  writeFileSync(
    config,
    [
      `accepted = ${JSON.stringify(ACCEPTED)}`,
      'ignore-build-dependencies = true',
      'ignore-dev-dependencies = true',
      // Our own workspace crates that are not published.
      'private = { ignore = true }',
      ''
    ].join('\n')
  );
  const manifests = [...new Set(CRATES[file].map((build) => build.manifest))];
  for (const manifest of manifests) {
    await run('cargo', ['fetch', '--locked', '--manifest-path', manifest]);
  }
  const builds = await Promise.all(
    CRATES[file].map(async (build) => {
      const report = await run('cargo', [
        'about',
        'generate',
        '--format',
        'json',
        '--fail',
        '--locked',
        '--offline',
        '--config',
        config,
        '--manifest-path',
        build.manifest,
        ...(build.workspace ? ['--workspace'] : []),
        ...build.targets.flatMap((target) => ['--target', target])
      ]);
      return { title: build.title, ...summarize(JSON.parse(report)) };
    })
  );
  writeFileSync(
    join(OUT, `crates-${file}.json`),
    JSON.stringify({ lockfiles: hash(LOCKFILES[file]), builds })
  );
}

function readCollected(path, lockfiles, remedy) {
  const full = join(ROOT, path);
  if (!existsSync(full)) throw new Refusal(`${path} is missing. ${remedy}`);
  const data = JSON.parse(readFileSync(full, 'utf8'));
  const now = hash(lockfiles);
  for (const lockfile of lockfiles) {
    if (data.lockfiles?.[lockfile] !== now[lockfile]) {
      throw new Refusal(
        `${path} was made before ${lockfile} last changed. ${remedy}`
      );
    }
  }
  return data;
}

// --- SPDX expressions, for the npm packages -------------------------------

export function accepts(expression) {
  const tokens = expression.match(/\(|\)|[^\s()]+/g) ?? [];
  let at = 0;
  const atom = () => {
    if (tokens[at] === '(') {
      at++;
      const ok = or();
      if (tokens[at++] !== ')') throw new Error('unbalanced');
      return ok;
    }
    let id = tokens[at++];
    if (!id || ['AND', 'OR', 'WITH', ')'].includes(id)) {
      throw new Error('expected a licence');
    }
    if (tokens[at] === 'WITH') id += ` WITH ${tokens[(at += 2) - 1]}`;
    return ACCEPTED.includes(id);
  };
  const and = () => {
    let ok = atom();
    while (tokens[at] === 'AND') {
      at++;
      ok = atom() && ok;
    }
    return ok;
  };
  const or = () => {
    let ok = and();
    while (tokens[at] === 'OR') {
      at++;
      ok = and() || ok;
    }
    return ok;
  };
  try {
    const ok = or();
    return ok && at === tokens.length;
  } catch {
    return false;
  }
}

/** @returns {Array<{name: string, version: string, licence: string, text: string | null, notice: string | null, author: string | null}>} */
function personOf(author) {
  if (!author) return null;
  return typeof author === 'string' ? author : (author.name ?? null);
}

function fileIn(dir, pattern) {
  const name = readdirSync(dir).find((file) => pattern.test(file));
  return name ? readFileSync(join(dir, name), 'utf8') : null;
}

/** The libraries inside the prebuilt bundles the build carries. */
function prebuiltPackages(bundled) {
  const found = [];
  for (const [bundle, config] of Object.entries(PREBUILT)) {
    if (!bundled.some((entry) => entry.name === bundle)) continue;
    const { map, copies, headers, notInstalled } = config;
    const root = join(ROOT, 'node_modules', bundle);
    const sources = JSON.parse(readFileSync(join(root, map), 'utf8')).sources;
    const own = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));
    const names = new Set(Object.keys(own.dependencies ?? {}));
    const copied = new Set();
    for (const source of sources) {
      const match = source.match(/node_modules\/((@[^/]+\/)?[^/]+)/);
      if (match) names.add(match[1]);
      const copy = source.match(new RegExp(`/${copies}/([^/]+)/`));
      if (copy) copied.add(copy[1]);
    }
    for (const name of [...copied].sort()) {
      const text = fileIn(join(root, copies, name), /^licen[cs]e/i);
      if (!text) {
        throw new Refusal(
          `${bundle} carries its own copy of ${name} with no licence file beside it. Find its licence and add it to PREBUILT in scripts/notices/generate.mjs.`
        );
      }
      found.push({
        name,
        version: `copy in ${bundle} ${own.version}`,
        license: /^(The )?MIT License/i.test(text.trim()) ? 'MIT' : null,
        licenseText: text,
        noticeText: null,
        author: null,
        inside: bundle
      });
    }
    const missing = [];
    for (const name of [...names].sort()) {
      const dir = [
        join(ROOT, 'node_modules', bundle, 'node_modules', name),
        join(ROOT, 'node_modules', name)
      ].find((candidate) => existsSync(join(candidate, 'package.json')));
      if (dir) {
        const pkg = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
        const header = headers?.[name];
        found.push({
          name,
          version: pkg.version,
          license: header?.licence ?? pkg.license ?? null,
          licenseText: fileIn(dir, /^licen[cs]e/i),
          noticeText: header
            ? leadingComment(join(dir, header.file))
            : fileIn(dir, /^notice/i),
          author: personOf(pkg.author),
          inside: bundle
        });
      } else if (notInstalled[name]) {
        const { version, licence } = notInstalled[name];
        found.push({
          name,
          version,
          license: licence,
          licenseText: readFileSync(
            join(UPSTREAM, `${bundle}-bundle`, name),
            'utf8'
          ),
          noticeText: null,
          author: null,
          inside: bundle
        });
      } else {
        missing.push(name);
      }
    }
    if (missing.length > 0) {
      throw new Refusal(
        `${bundle}'s prebuilt bundle carries ${missing.join(', ')}, which are not installed here. Add each to notInstalled in PREBUILT, with its licence file in scripts/notices/upstream/${bundle}-bundle/.`
      );
    }
  }
  return found;
}

function npmPackages(collected) {
  const refused = [];
  const entries = [
    ...collected.packages,
    ...prebuiltPackages(collected.packages)
  ];
  const packages = entries.map((entry) => {
    const licence =
      CLARIFIED[`${entry.name}@${entry.version}`] ?? entry.license;
    if (!licence || !accepts(licence)) {
      refused.push(
        `${entry.name}@${entry.version}: ${entry.license ?? 'no licence'}`
      );
    }
    return {
      name: entry.name,
      version: entry.version,
      licence,
      text: entry.licenseText,
      notice: entry.noticeText,
      author: entry.author,
      inside: entry.inside ?? null
    };
  });
  if (refused.length > 0) {
    throw new Refusal(
      `These bundled npm packages state no licence the notices accept:\n  ${refused.join('\n  ')}\nRead each one's licence. If it is fine to ship, add it to ACCEPTED or CLARIFIED in scripts/notices/generate.mjs.`
    );
  }
  return packages;
}

function checkPinned(kind, found) {
  const moved = [];
  for (const [name, versions] of Object.entries(PINNED[kind])) {
    const now = [...new Set(found.get(name) ?? [])].sort();
    if (now.join() !== [...versions].sort().join()) {
      moved.push(
        `${name}: written for ${versions.join(', ')}, the builds carry ${now.join(', ') || 'none'}`
      );
    }
  }
  if (moved.length > 0) {
    throw new Refusal(
      `The hand-written entries in sections 1 and 2 describe other versions:\n  ${moved.join('\n  ')}\nRead those entries and scripts/notices/upstream/README.md again, update them, then update PINNED in scripts/notices/generate.mjs.`
    );
  }
}

// --- Text -----------------------------------------------------------------

const RULE = '='.repeat(79);
const SUB = '-'.repeat(79);

const lines = (text) => text.split(/\r\n|\r|\n/);
const strip = (text) => text.replace(/^\n+|\n+$/g, '');

function read(path, start, end) {
  return strip(lines(readFileSync(path, 'utf8')).slice(start, end).join('\n'));
}

function fill(paragraph) {
  const out = [];
  let line = '';
  for (const word of paragraph.split(/\s+/).filter(Boolean)) {
    if (line && line.length + 1 + word.length > 79) {
      out.push(line);
      line = word;
    } else {
      line = line ? `${line} ${word}` : word;
    }
  }
  if (line) out.push(line);
  return out.join('\n');
}

function wrap(text) {
  return text.trim().split('\n\n').map(fill).join('\n\n');
}

function indent(text, prefix) {
  return text
    .split('\n')
    .map((line) => (line.trim() ? prefix + line : line))
    .join('\n');
}

class Document {
  out = [];
  add(text) {
    this.out.push(text);
  }
  section(title) {
    this.add(RULE);
    this.add(title);
    this.add(RULE);
    this.add('');
  }
  item(name, body) {
    this.add(name);
    this.add(indent(wrap(body), '  '));
    this.add('');
  }
  text() {
    return `${this.out.join('\n').replace(/\n+$/, '')}\n`;
  }
}

function afmNotices() {
  const require = createRequire(
    createRequire(import.meta.url).resolve('pdf-lib')
  );
  const lib = join(
    dirname(require.resolve('@pdf-lib/standard-fonts/package.json')),
    'lib'
  );
  const found = new Map();
  for (const file of readdirSync(lib)
    .filter((file) => file.endsWith('.compressed.json'))
    .sort()) {
    const name = file.split('.')[0];
    if (name === 'all-encodings') continue;
    const data = JSON.parse(
      inflateSync(
        Buffer.from(JSON.parse(readFileSync(join(lib, file), 'utf8')), 'base64')
      ).toString('utf8')
    );
    found.set(data.Notice, [...(found.get(data.Notice) ?? []), name]);
  }
  return [...found].map(([notice, faces]) => [faces.join(', '), notice]);
}

/**
 * Every licence text once, with the crates and packages that use it, then
 * the NOTICE files.
 */
function libraryTexts(doc, letter, crateBuilds, packages) {
  const texts = new Map();
  const use = (id, text, kind, user) => {
    const key = strip(
      lines(text)
        .map((line) => line.trimEnd())
        .join('\n')
    );
    const entry = texts.get(key) ?? {
      id,
      text: key,
      crates: new Set(),
      npm: new Set()
    };
    entry[kind].add(user);
    texts.set(key, entry);
  };
  for (const build of crateBuilds) {
    for (const { id, text, users } of build.texts) {
      for (const user of users) use(id, text, 'crates', user);
    }
    for (const krate of build.crates) {
      if (krate.vendored) {
        use(
          VENDORED[krate.name].licence,
          krate.vendored,
          'crates',
          `${krate.name} ${krate.version} (${VENDORED[krate.name].what})`
        );
      }
    }
  }
  const bare = new Map();
  for (const pkg of packages) {
    const user = `${pkg.name} ${pkg.version}`;
    if (pkg.text) {
      use(pkg.licence, pkg.text, 'npm', user);
    } else {
      bare.set(pkg.licence, [...(bare.get(pkg.licence) ?? []), pkg]);
    }
  }
  for (const [licence, users] of bare) {
    // Each licence the expression names that LICENSES/ has a text for.
    const ids = licence
      .split(/[\s()]+/)
      .filter((id) => id && !['AND', 'OR', 'WITH'].includes(id))
      .filter((id) => existsSync(join(ROOT, 'LICENSES', `${id}.txt`)));
    if (ids.length === 0) {
      throw new Refusal(
        `${users.map((pkg) => pkg.name).join(', ')} ship no licence text, and LICENSES/ has none for ${licence}.`
      );
    }
    for (const id of ids) {
      // The standard text, without its placeholder copyright line: the
      // holders are named with the packages.
      const text = lines(
        readFileSync(join(ROOT, 'LICENSES', `${id}.txt`), 'utf8')
      )
        .filter((line) => !/^Copyright.*<(year|owner)>/.test(line))
        .join('\n');
      for (const pkg of users) {
        use(
          `${id}, the standard text: the package ships none`,
          text,
          'npm',
          pkg.author
            ? `${pkg.name} ${pkg.version} (${pkg.author})`
            : `${pkg.name} ${pkg.version}`
        );
      }
    }
  }

  const sorted = [...texts.values()].sort(
    (a, b) =>
      a.id.localeCompare(b.id) ||
      [...a.crates, ...a.npm][0].localeCompare([...b.crates, ...b.npm][0])
  );
  doc.section(`${letter}. LICENCES OF THE LIBRARIES`);
  doc.add(
    wrap(`
Each licence text the libraries above carry, with the crates and packages that
carry it.
`)
  );
  doc.add('');
  const order = (set) => [...set].sort((a, b) => a.localeCompare(b));
  for (const entry of sorted) {
    doc.add(SUB);
    doc.add(entry.id);
    if (entry.crates.size) {
      doc.add(fill(`Crates: ${order(entry.crates).join(', ')}`));
    }
    if (entry.npm.size) {
      doc.add(fill(`npm packages: ${order(entry.npm).join(', ')}`));
    }
    doc.add(SUB);
    doc.add(entry.text);
    doc.add('');
  }

  const notices = new Map();
  for (const build of crateBuilds) {
    for (const krate of build.crates) {
      if (krate.notice && !QUOTED_NOTICES.includes(krate.name)) {
        notices.set(`${krate.name} ${krate.version}`, krate.notice);
      }
    }
  }
  for (const pkg of packages) {
    if (pkg.notice) notices.set(`${pkg.name} ${pkg.version}`, pkg.notice);
  }
  if (notices.size === 0) return;
  const next = String.fromCharCode(letter.charCodeAt(0) + 1);
  doc.section(`${next}. NOTICE FILES OF THE LIBRARIES`);
  for (const [user, notice] of [...notices].sort(([a], [b]) =>
    a.localeCompare(b)
  )) {
    doc.add(SUB);
    doc.add(user);
    doc.add(SUB);
    doc.add(
      strip(
        lines(notice)
          .map((line) => line.trimEnd())
          .join('\n')
      )
    );
    doc.add('');
  }
}

function crateLists(doc, builds) {
  for (const build of builds) {
    doc.add(`${build.title}:`);
    doc.add('');
    for (const krate of [...build.crates].sort(
      (a, b) =>
        a.name.localeCompare(b.name) || a.version.localeCompare(b.version)
    )) {
      const vendored = krate.vendored
        ? `; ${VENDORED[krate.name].what}: ${VENDORED[krate.name].licence}`
        : '';
      doc.add(
        `  ${krate.name} ${krate.version} (${krate.licences.join(' AND ')}${vendored})`
      );
    }
    doc.add('');
  }
}

function appNotices() {
  const crates = readCollected(
    '.output/notices/crates-app.json',
    LOCKFILES.app,
    'Run `node scripts/notices/generate.mjs crates app`.'
  );
  const web = readCollected(
    BUNDLED_PACKAGES,
    ['pnpm-lock.yaml'],
    'Run `pnpm build`.'
  );
  const packages = npmPackages(web);
  const versions = (entries) => {
    const found = new Map();
    for (const { name, version } of entries) {
      found.set(name, [...(found.get(name) ?? []), version]);
    }
    return found;
  };
  checkPinned('npm', versions(packages));
  checkPinned('crates', versions(crates.builds.flatMap((b) => b.crates)));

  const crate = (name) =>
    crates.builds.flatMap((b) => b.crates).find((k) => k.name === name);
  const typstNotice = strip(lines(crate('typst-assets').notice).join('\n'));
  const ofl = strip(lines(typstNotice).slice(9, 95).join('\n'));
  const unicode = crates.builds
    .flatMap((b) => b.texts)
    .find((t) =>
      t.users.includes(
        `icu_segmenter_data ${PINNED.crates.icu_segmenter_data[0]}`
      )
    );
  const pica = packages.find((pkg) => pkg.name === 'pica');

  const doc = new Document();
  const add = (text) => doc.add(text);
  add('THIRD-PARTY NOTICES FOR MINDSTREAM NOTES');
  add('');
  add(
    wrap(`
Mindstream Notes is available under the MIT or the Apache 2.0 licence, at your
option, and its sync server under the GNU AGPL 3.0. The source repository holds
those texts: https://github.com/jannikgohr/mindstream-notes

The builds also carry fonts, data and compiled code that others made. This file
names each of them, says which builds carry it and under which licence, and
then gives the licence texts. The builds are:
`)
  );
  add('');
  add(`  [all]     every build: the desktop and Android apps, the web app the sync
            server's image hosts, and the web demo
  [web]     only the web app the sync server's image hosts, and the web demo`);
  add('');
  add(
    wrap(`
Sections 1 and 2 name the fonts, data and compiled code from others, sections 3
and 4 the Rust crates and npm packages the builds are made from. The sync
server's own crates are listed in the THIRD-PARTY-NOTICES.txt file of its image.
`)
  );
  add('');

  doc.section('1. FONTS');
  doc.item(
    'KaTeX fonts [all], drawing formulas in notes',
    `
Copyright (c) 2009-2010, Design Science, Inc. (www.mathjax.org). Copyright (c)
2014-2018 Khan Academy (www.khanacademy.org), with Reserved Font Names KaTeX_AMS,
KaTeX_Caligraphic, KaTeX_Fraktur, KaTeX_Main, KaTeX_Math, KaTeX_SansSerif,
KaTeX_Script, KaTeX_Size1, KaTeX_Size2, KaTeX_Size3, KaTeX_Size4 and
KaTeX_Typewriter. SIL Open Font License 1.1 (section A). From the katex package;
source: https://github.com/KaTeX/katex-fonts
`
  );
  add(
    wrap(`
Fonts of the drawing editor [all], from the @excalidraw/excalidraw package
(https://github.com/excalidraw/excalidraw):
`)
  );
  add('');
  for (const [name, body] of [
    [
      'Excalifont',
      'Copyright (c) 2024 by Excalidraw. SIL Open Font License 1.1 (section A). https://plus.excalidraw.com/excalifont'
    ],
    [
      'Virgil',
      'Copyright (c) 2011 by Your Own Font Foundry. SIL Open Font License 1.1 (section A). https://github.com/excalidraw/virgil'
    ],
    [
      'Assistant',
      "Copyright 2020 The Assistant Project Authors (https://github.com/hafontia/Assistant). Copyright 2010 The Source Sans Pro Authors (https://github.com/adobe-fonts/source-sans-pro), with Reserved Font Name 'Source'. SIL Open Font License 1.1 (section A)."
    ],
    [
      'Cascadia Code',
      'Copyright (c) 2020 Microsoft Corporation. SIL Open Font License 1.1 (section A). https://github.com/microsoft/cascadia-code'
    ],
    [
      'Lilita One',
      'Copyright (c) 2011 Juan Montoreano, with Reserved Font Name "Lilita One". SIL Open Font License 1.1 (section A).'
    ],
    [
      'Nunito',
      'Copyright 2014 The Nunito Project Authors (https://github.com/googlefonts/nunito). SIL Open Font License 1.1 (section A).'
    ],
    [
      'Xiaolai SC',
      'Copyright (c) 2020 LXGW. SIL Open Font License 1.1 (section A). https://github.com/lxgw/kose-font'
    ],
    [
      'Comic Shanns',
      'Copyright (c) 2018 Shannon Miwa, (c) 2023 Jesus Gonzalez, (c) 2023 Rodrigo Batista de Moraes, (c) 2024 Fini Jastrow, (c) 2024 Kyle Beechly. MIT License (section B).'
    ],
    [
      'Liberation Sans 1.05',
      "Digitized data copyright (c) 2007 Ascender Corporation. Copyright (c) 2007 Red Hat, Inc. LIBERATION is a trademark of Red Hat, Inc. GNU General Public License 2.0 with the exceptions in Red Hat's licence agreement (section C). The font file is distributed unchanged, as Excalidraw ships it. https://github.com/liberationfonts/liberation-fonts"
    ]
  ]) {
    doc.item(`  ${name}`, body);
  }
  doc.item(
    'Roboto [all], in notes exported as PDF',
    `
Copyright 2011 The Roboto Project Authors
(https://github.com/googlefonts/roboto-classic). SIL Open Font License 1.1
(section A). From the pdfmake package.
`
  );
  doc.item(
    'Fonts of the Typst compiler [web]',
    `
Libertinus Serif, New Computer Modern and New Computer Modern Math, DejaVu Sans
Mono, and stand-ins for the standard PDF fonts from PDFium. Their notice and
licences are in section F, as the typst-assets package gives them. One face,
NewCM10-Regular, is under the GNU General Public License 3.0 or later with a font
exception and a distribution exception.
`
  );

  doc.section('2. COMPILED CODE AND DATA');
  doc.item(
    'HarfBuzz font subsetter as WebAssembly [all], in the drawing editor',
    `
From harfbuzzjs 0.3.6, which @excalidraw/excalidraw bundles. The harfbuzzjs
wrapper: copyright (c) 2019 Ebrahim Byagowi, MIT License (section B), with the
Apache License 2.0 (section D) for its Zephyr libc functions and for emmalloc
from the Emscripten project. https://github.com/harfbuzz/harfbuzzjs. HarfBuzz
itself, under its own licence (section G). https://github.com/harfbuzz/harfbuzz
`
  );
  doc.item(
    'WOFF2 converter as WebAssembly [all], in the drawing editor',
    `
From fonteditor-core 2.4.0, which @excalidraw/excalidraw bundles. Copyright (c)
2014 ecomfe. https://github.com/kekee000/fonteditor-core. It is built from
Google's WOFF2 library, copyright (c) 2013-2017 by the WOFF2 Authors
(https://github.com/google/woff2), and Brotli, copyright (c) 2009, 2010,
2013-2016 by the Brotli Authors (https://github.com/google/brotli). All three
under the MIT License (section B).
`
  );
  doc.item(
    'Metrics of the 14 standard PDF fonts [all], in annotated and print-ready PDF exports',
    `
Font metrics from Adobe's AFM files for the 14 standard PDF fonts. The metrics
were converted from the AFM files into compressed JSON by
@pdf-lib/standard-fonts 1.0.0 (https://github.com/Hopding/standard-fonts),
which pdf-lib uses. Adobe's notice for the AFM files is in section H. The
copyright notice of each file, as it gives it:
`
  );
  for (const [faces, notice] of afmNotices()) {
    add(indent(wrap(`${faces}: ${notice}`), '    '));
    add('');
  }
  doc.item(
    'pica image resizer as WebAssembly [all]',
    `
From pica 7.1.1. Copyright (C) 2014-2017 by Vitaly Puzrin. MIT License (section
B). https://github.com/nodeca/pica
`
  );
  doc.item(
    'Typst compiler as WebAssembly [web], for Typst notes',
    `
Typst 0.15.1 (https://github.com/typst/typst), under the Apache License 2.0
(section D). The fonts, colour profiles and data it embeds are listed with their
licences in section F. Its bibliography styles and locales come from the Citation
Style Language project, under the Creative Commons Attribution-ShareAlike 3.0
licence: https://creativecommons.org/licenses/by-sa/3.0/ (from hayagriva 0.10.1,
https://github.com/typst/hayagriva). Its text segmentation data is from the
ICU4X project, under the Unicode License v3 (section E). Typst's own notice, for
code and data it took from others, is in section I. Its hyphenation patterns come
from hypher 0.1.8 (https://github.com/typst/hypher); the notice of each pattern
file is in section J.
`
  );
  doc.item(
    "SQLite as WebAssembly [web], the browser app's database",
    `
SQLite 3.53.0 (https://sqlite.org) is in the public domain. Built with
sqlite-wasm-rs 0.5.5 (https://github.com/Spxg/sqlite-wasm-rs), copyright (c)
2024 Spxg, MIT License (section B), which adds parts of musl libc (copyright (c)
2005-2020 Rich Felker et al.; qsort copyright (C) 2011 by Valentin Ochs) and
the printf library by Eyal Rozenberg and Marco Paland (copyright (c) 2014-2024),
all under the MIT License (section B).
`
  );

  doc.section('3. RUST CRATES');
  add(
    wrap(`
The Rust crates each build is compiled from, with the licence each is used
under. Section L gives their licence texts.
`)
  );
  add('');
  crateLists(doc, crates.builds);

  doc.section('4. NPM PACKAGES [all]');
  add(
    wrap(`
The npm packages bundled into the app's JavaScript, with the licence each
states. Section L gives their licence texts. A package that comes inside
another's prebuilt bundle is named with it; its version is the one installed
with the source, and the bundle may carry another.
`)
  );
  add('');
  for (const pkg of [...packages].sort(
    (a, b) =>
      a.name.localeCompare(b.name) ||
      a.version.localeCompare(b.version) ||
      (a.inside ?? '').localeCompare(b.inside ?? '')
  )) {
    const inside = pkg.inside ? `, inside ${pkg.inside}` : '';
    add(`  ${pkg.name} ${pkg.version} (${pkg.licence}${inside})`);
  }
  add('');

  doc.section('A. SIL OPEN FONT LICENSE 1.1');
  add(ofl);
  add('');

  doc.section('B. MIT LICENSE');
  add(
    wrap(`
The copyright lines are given with each part above. The licence text is the same
for each of them:
`)
  );
  add('');
  add(strip(lines(pica.text).slice(4).join('\n')));
  add('');

  doc.section('C. LIBERATION FONT LICENCE (GPL 2.0 WITH EXCEPTIONS)');
  add(read(join(UPSTREAM, 'liberation-exceptions.txt')));
  add('');
  add(SUB);
  add('');
  add(read(join(UPSTREAM, 'GPL-2')));
  add('');

  doc.section('D. APACHE LICENSE 2.0');
  add(read(join(ROOT, 'LICENSES/Apache-2.0.txt')));
  add('');

  doc.section('E. UNICODE LICENSE V3');
  add(strip(lines(unicode.text).join('\n')));
  add('');

  doc.section('F. TYPST-ASSETS NOTICE');
  add(
    wrap(`
The notice of typst-assets 0.15.1 (https://github.com/typst/typst-assets), the
fonts and data the Typst compiler embeds, as that package gives it:
`)
  );
  add('');
  add(typstNotice);
  add('');

  doc.section('G. HARFBUZZ LICENCE');
  add(read(join(UPSTREAM, 'harfbuzz-COPYING')));
  add('');

  doc.section('H. ADOBE NOTICE FOR THE CORE 14 AFM FILES');
  add(read(join(UPSTREAM, 'adobe-afm-notice.txt')));
  add('');

  doc.section('I. TYPST NOTICE');
  add(
    wrap(`
The notice of Typst 0.15.1 (https://github.com/typst/typst), as it gives it:
`)
  );
  add('');
  add(read(join(UPSTREAM, 'typst-NOTICE')));
  add('');

  doc.section('J. HYPHENATION PATTERNS');
  add(
    wrap(`
hypher 0.1.8 compiles these pattern files of the hyph-utf8 project into the
Typst compiler. The leading comment of each file, with its copyright and licence
notices, as the file gives it
(https://github.com/typst/hypher/tree/v0.1.8/patterns). The LaTeX Project Public
License that several of them name is in section K. The GNU General Public
License 2.0 that the Slovak patterns name is in section C.
`)
  );
  add('');
  const hypher = join(UPSTREAM, 'hypher');
  for (const file of readdirSync(hypher).sort()) {
    const head = [];
    for (const line of lines(readFileSync(join(hypher, file), 'utf8'))) {
      const trimmed = line.trim();
      if (trimmed && !trimmed.startsWith('%')) break;
      head.push(line);
    }
    while (head.length && !head.at(-1).replace(/^[% \t]+|[% \t]+$/g, '')) {
      head.pop();
    }
    add(SUB);
    add(file);
    add(SUB);
    add(head.join('\n'));
    add('');
  }

  doc.section('K. LATEX PROJECT PUBLIC LICENSE 1.3C');
  add(read(join(UPSTREAM, 'lppl-1-3c.txt')));
  add('');

  libraryTexts(doc, 'L', crates.builds, packages);
  return doc.text();
}

function serverNotices() {
  const crates = readCollected(
    '.output/notices/crates-server.json',
    LOCKFILES.server,
    'Run `node scripts/notices/generate.mjs crates server`.'
  );
  const doc = new Document();
  doc.add('THIRD-PARTY NOTICES FOR THE MINDSTREAM NOTES SYNC SERVER');
  doc.add('');
  doc.add(
    wrap(`
The sync server is available under the GNU AGPL 3.0. The source repository
holds its text: https://github.com/jannikgohr/mindstream-notes

The server is compiled from Rust crates that others made. This file names each
of them with the licence it is used under, then gives the licence texts. The
web app the server's image hosts carries its own notices, at
THIRD-PARTY-NOTICES.txt in its web directory.
`)
  );
  doc.add('');
  doc.section('1. RUST CRATES');
  crateLists(doc, crates.builds);
  libraryTexts(doc, 'A', crates.builds, []);
  return doc.text();
}

const RENDER = { app: appNotices, server: serverNotices };

async function main() {
  const [command, only] = process.argv.slice(2);
  const files = only ? [only] : ['app', 'server'];
  if (
    !['crates', 'write', 'check'].includes(command) ||
    !files.every((file) => file in FILES)
  ) {
    console.error(
      'Usage: node scripts/notices/generate.mjs crates|write|check [app|server]'
    );
    process.exit(2);
  }
  if (command === 'crates') {
    for (const file of files) await collectCrates(file);
    return;
  }
  let stale = false;
  for (const file of files) {
    const path = join(ROOT, FILES[file]);
    const text = RENDER[file]();
    if (command === 'write') {
      writeFileSync(path, text);
      console.log(`${FILES[file]}: ${lines(text).length - 1} lines`);
      continue;
    }
    const old = existsSync(path) ? readFileSync(path, 'utf8') : '';
    if (old === text) continue;
    stale = true;
    const a = lines(old);
    const b = lines(text);
    const at = a.findIndex((line, i) => line !== b[i]);
    console.error(
      `${FILES[file]} is out of date. First difference at line ${at + 1}:\n- ${a[at] ?? ''}\n+ ${b[at] ?? ''}`
    );
  }
  if (stale) {
    console.error(
      '\nRegenerate it: `pnpm build`, then `pnpm notices`. See CONTRIBUTING.md.'
    );
    process.exit(1);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    if (!(error instanceof Refusal)) throw error;
    console.error(error.message);
    process.exit(1);
  });
}
