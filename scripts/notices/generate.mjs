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
// since. They keep each file's hand-written part, everything above its first
// generated section, as it is. See CONTRIBUTING.md.
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync
} from 'node:fs';
import { dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const OUT = join(ROOT, '.output/notices');
const NOTICES = join(ROOT, 'scripts/notices');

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

// Licences that ask for the source to be available. A crate under one of
// them, or compiling in C code that offers one, gets a line naming the
// crates.io page of its exact version, where its source can be downloaded.
const SOURCE_OFFERED = ['MPL-2.0', 'GPL-2.0-or-later'];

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
      title: 'The mindstream program for the command line',
      manifest: 'src-tauri/cli/Cargo.toml',
      targets: DESKTOP
    },
    {
      title: "The web app's storage engine, as WebAssembly [web]",
      manifest: 'src-tauri/browser-wasm/Cargo.toml',
      features: ['sync'],
      targets: WASM
    },
    {
      title: "The web app's note importer, as WebAssembly [web]",
      manifest: 'src-tauri/browser-import-wasm/Cargo.toml',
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

// The parts sections 1 and 2 of the app's file describe by hand, at the
// versions they were checked at. When the builds carry another version,
// `check` fails: read the entry and the licence texts it points to in the
// file again, update them, then update the version here.
const PINNED = {
  npm: {
    '@excalidraw/excalidraw': ['0.18.1'],
    katex: ['0.16.47', '0.18.4', '0.19.1'],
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
    licence: 'AFL-2.1 OR GPL-2.0-or-later',
    // Of a choice, the most permissive.
    usedUnder: 'AFL-2.1'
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
// from the copies installed here, or for those that are not installed from
// scripts/notices/<bundle>-bundle/, copied from their npm packages at the
// installed.
// package's licence file does not.
const PREBUILT = {
  pdfmake: {
    map: 'build/pdfmake.js.map',
    copies: 'src/3rd-party',
    notInstalled: {
      // The version the bundle names.
      'core-js': { version: '3.50.0', licence: 'MIT' },
      'expose-loader': { version: '5.0.1', licence: 'MIT' },
      'file-saver': { version: '2.0.5', licence: 'MIT' }
    }
  }
};

// npm packages with code under another licence than their licence file
// gives, stated only in a source file's header comment. The header goes
// into the notices with the package, under the licence given here. Another
// version, or a header that no longer says it, refuses until it is read again.
const SOURCE_NOTICES = {
  brotli: {
    versions: ['1.3.3'],
    file: 'dec/decode.js',
    licence: 'MIT AND Apache-2.0',
    says: /Licensed under the Apache License, Version 2\.0/
  },
  pako: {
    versions: ['1.0.11', '2.0.3'],
    file: 'lib/zlib/deflate.js',
    licence: 'MIT AND Zlib',
    says: /This software is provided 'as-is'/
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
  // The copyright lines first, where the notices look for them.
  const holders = copyrightLines(
    join(dirname(krate.manifest_path), vendored.sources)
  );
  return `${holders.join('\n')}\n\n${readFileSync(path, 'utf8')}`;
}

/** UTF-8, or Latin-1 for the older sources that are not. */
function decode(bytes) {
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return bytes.toString('latin1');
  }
}

function copyrightLines(dir) {
  const found = new Set();
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      for (const line of copyrightLines(path)) found.add(line);
    } else if (/\.(c|h)$/.test(entry.name)) {
      for (const line of lines(decode(readFileSync(path)))) {
        const match = line.match(/^[\s/*#]*(Copyright\b.*?)[\s*/]*$/);
        if (match) found.add(match[1]);
      }
    }
  }
  return [...found].sort();
}

/** The leading comment of a source file. */
function leadingComment(path) {
  const all = lines(readFileSync(path, 'utf8'));
  let at = all.findIndex(
    (line) => line.trim() && !/^\s*['"]use strict['"];?\s*$/.test(line)
  );
  if (at < 0) return null;
  const head = [];
  if (/^\s*\/\*/.test(all[at])) {
    for (; at < all.length; at++) {
      head.push(all[at]);
      if (all[at].includes('*/')) break;
    }
  } else {
    for (; at < all.length && /^\s*\/\//.test(all[at]); at++)
      head.push(all[at]);
  }
  return head.length ? head.join('\n').trim() : null;
}

/** Where the copy of an npm package at this version is installed. */
function installedDir(name, version) {
  const found = [];
  const look = (modules, depth) => {
    const dir = join(modules, name);
    if (existsSync(join(dir, 'package.json'))) found.push(dir);
    if (depth === 0 || !existsSync(modules)) return;
    for (const entry of readdirSync(modules, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const scoped = entry.name.startsWith('@')
        ? readdirSync(join(modules, entry.name)).map((sub) =>
            join(modules, entry.name, sub)
          )
        : [join(modules, entry.name)];
      for (const pkg of scoped) look(join(pkg, 'node_modules'), depth - 1);
    }
  };
  look(join(ROOT, 'node_modules'), 2);
  return found.find(
    (dir) =>
      JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8')).version ===
      version
  );
}

/** The copyright a crate's LICENSE.spdx declares, if it has one. */
function spdxCopyright(dir) {
  const path = join(dir, 'LICENSE.spdx');
  if (!existsSync(path)) return null;
  const match = readFileSync(path, 'utf8').match(
    /^PackageCopyrightText:\s*(?:<text>)?(.*?)(?:<\/text>)?\s*$/m
  );
  return match ? `Copyright ${match[1].replace(/^copyright\s+/i, '')}` : null;
}

/** Ours, not a dependency: a path crate outside a vendor/ folder, or a
 *  crate from the Folio repository. */
function own(krate) {
  if (krate.source?.startsWith('git+https://github.com/jannikgohr/folio?'))
    return true;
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
    .map((krate) => {
      // cargo-about reports `X WITH Y` as X, and when a crate ships no
      // licence file it prints X's text alone.
      const exception = krate.license?.match(/([\w.-]+) WITH ([\w.-]+)/);
      return {
        name: krate.name,
        version: krate.version,
        licences: [
          ...new Set(licences.get(`${krate.name} ${krate.version}`))
        ].map((id) => (exception && id === exception[1] ? exception[0] : id)),
        notice: noticeOf(dirname(krate.manifest_path)),
        vendored: vendoredText(krate),
        spdxCopyright: spdxCopyright(dirname(krate.manifest_path))
      };
    });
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
        ...(build.features?.length
          ? ['--features', build.features.join(' ')]
          : []),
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
    const { map, copies, notInstalled } = config;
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
        found.push({
          name,
          version: pkg.version,
          license: pkg.license ?? null,
          licenseText: fileIn(dir, /^licen[cs]e/i),
          noticeText: fileIn(dir, /^notice/i),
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
            join(NOTICES, `${bundle}-bundle`, name),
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
        `${bundle}'s prebuilt bundle carries ${missing.join(', ')}, which are not installed here. Add each to notInstalled in PREBUILT, with its licence file in scripts/notices/${bundle}-bundle/.`
      );
    }
  }
  return found;
}

// Ours, not a dependency: built from the Folio repository, like the Folio
// crates that `own` leaves out. Folio's own dependencies are listed.
const OWN_PACKAGES = new Set(['folio-codemirror']);

function npmPackages(collected) {
  const refused = [];
  const entries = [
    ...collected.packages,
    ...prebuiltPackages(collected.packages)
  ].filter((entry) => !OWN_PACKAGES.has(entry.name));
  const packages = entries.map((entry) => {
    const source = SOURCE_NOTICES[entry.name];
    let notice = entry.noticeText;
    if (source) {
      const dir = installedDir(entry.name, entry.version);
      notice =
        dir && existsSync(join(dir, source.file))
          ? leadingComment(join(dir, source.file))
          : null;
      if (
        !source.versions.includes(entry.version) ||
        !notice ||
        !source.says.test(notice)
      ) {
        throw new Refusal(
          `${entry.name}@${entry.version} is not a version SOURCE_NOTICES was checked for, or its ${source.file} header changed. Find where its other licence is stated now and update SOURCE_NOTICES in scripts/notices/generate.mjs.`
        );
      }
    }
    const licence =
      source?.licence ??
      CLARIFIED[`${entry.name}@${entry.version}`] ??
      entry.license;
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
      notice,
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
      `The hand-written entries in sections 1 and 2 describe other versions:\n  ${moved.join('\n  ')}\nRead those entries in ${FILES.app} again, update them by hand, then update PINNED in scripts/notices/generate.mjs.`
    );
  }
}

// --- Text -----------------------------------------------------------------

const RULE = '='.repeat(79);
const SUB = '-'.repeat(79);

const lines = (text) => text.split(/\r\n|\r|\n/);
const strip = (text) => text.replace(/^\n+|\n+$/g, '');

// Where the generated part of each file starts. Everything above it is
// written by hand, in the file itself, and kept as it is.
const FIRST = { app: '3. RUST CRATES', server: '1. RUST CRATES' };

function handPart(file) {
  const path = join(ROOT, FILES[file]);
  const text = existsSync(path)
    ? readFileSync(path, 'utf8').replace(/\r\n/g, '\n')
    : '';
  const at = text.indexOf(`${RULE}\n${FIRST[file]}\n`);
  if (at < 0) {
    throw new Refusal(
      `${FILES[file]} has no "${FIRST[file]}" section. The part above it is written by hand; restore it from git.`
    );
  }
  return text.slice(0, at);
}

/** Greedy fill to 79 columns, with a prefix for the first and later lines. */
function fill(text, first = '', rest = first) {
  const out = [];
  let line = first;
  let empty = true;
  for (const word of text.split(/\s+/).filter(Boolean)) {
    if (!empty && line.length + 1 + word.length > 79) {
      out.push(line);
      line = rest + word;
    } else {
      line = empty ? line + word : `${line} ${word}`;
    }
    empty = false;
  }
  if (!empty) out.push(line);
  return out.join('\n');
}

function section(out, title) {
  out.push(RULE, title, RULE, '');
}

const COPYRIGHT = /^(copyright\b|\(c\)\s|©)/i;
// The blanks licence templates leave for the holder to fill in.
const PLACEHOLDER =
  /<(year|owner|copyright holders?|name of copyright owner)>|[[{]yyyy[\]}]|[[{]name of copyright owner[\]}]|\[fullname\]|\bYEAR\b.*\bAUTHOR\b/i;
const RESERVED = /^all rights reserved\.?$/i;
const SKIP = /^copyright and permission notice$/i;
const TITLE =
  /^\W*(the\s+)?[\w.\- ]{0,30}licen[cs]e(\s+v?[\d.]+)?\W*(\([\w.\- ]+\))?\W*$/i;
// The Apache License's advice on applying it, after its terms. Projects
// often fill in their own copyright line there. Anything after it, such as
// an exception or further licences, stays.
const APACHE_APPENDIX =
  /(END OF TERMS AND CONDITIONS\s*)(APPENDIX: How to apply the Apache License to your work\.[\s\S]*?limitations under the License\.)/;

/**
 * A licence quoted from a source file's header: the leading comment, without
 * its markers or the code after it.
 */
function uncomment(text) {
  // Not doc comments (`//!`, `///`), which are code. `#` is left alone: it
  // starts Markdown headings in licence files.
  const marker = /^\s*(\/\/(?![!/])|\/?\*+\/?)\s?/;
  const all = lines(text);
  const first = all.findIndex((line) => line.trim());
  if (first < 0 || !/^\s*(\/\/|\/\*)/.test(all[first])) return text;
  const head = [];
  for (const line of all.slice(first)) {
    if (line.trim() && !marker.test(line)) break;
    head.push(line.replace(marker, ''));
  }
  return head.join('\n');
}

/**
 * A licence text's copyright lines, and the rest. Texts that differ only
 * there are printed once, with each user's copyright lines.
 */
export function splitHolders(text) {
  let rest = uncomment(text);
  const take = (holders, line) => {
    if (RESERVED.test(line) && holders.length) {
      holders[holders.length - 1] += ` ${line}`;
    } else if (COPYRIGHT.test(line) && !PLACEHOLDER.test(line)) {
      holders.push(line);
    }
  };
  const fromAppendix = [];
  const appendix = rest.match(APACHE_APPENDIX);
  if (appendix) {
    for (const line of lines(appendix[2])) take(fromAppendix, line.trim());
    const after = rest.slice(appendix.index + appendix[0].length);
    rest = `${rest.slice(0, appendix.index)}${appendix[1].trimEnd()}\n\n${after.replace(/^\s*\n/, '')}`;
  }
  const holders = [];
  const all = lines(rest).map((line) => line.trimEnd());
  let at = 0;
  for (; at < all.length; at++) {
    const line = all[at].trim();
    if (!line || SKIP.test(line) || (line.length <= 40 && TITLE.test(line))) {
      continue;
    }
    if (!COPYRIGHT.test(line) && !(RESERVED.test(line) && holders.length)) {
      break;
    }
    take(holders, line);
  }
  return {
    holders: [...holders, ...fromAppendix],
    body: strip(all.slice(at).join('\n'))
  };
}

/**
 * The licence texts of the crates and packages, each once, with the users
 * of each and their copyright lines; then their NOTICE files.
 */
function libraryTexts(out, letter, crateBuilds, packages) {
  const texts = new Map();
  // `own` false: a standard text whose copyright lines are not the user's.
  const use = (id, text, kind, user, extra = [], own = true) => {
    const split = splitHolders(text);
    const holders = own ? split.holders : [];
    const { body } = split;
    const key = body.replace(/\s+/g, ' ').trim();
    const entry = texts.get(key) ?? {
      id,
      body,
      crates: new Map(),
      npm: new Map()
    };
    entry[kind].set(user, [
      ...new Set([...(entry[kind].get(user) ?? []), ...holders, ...extra])
    ]);
    texts.set(key, entry);
  };
  const crates = new Map();
  for (const build of crateBuilds) {
    for (const krate of build.crates) {
      crates.set(`${krate.name} ${krate.version}`, krate);
    }
  }
  for (const build of crateBuilds) {
    for (const { id, text, users } of build.texts) {
      for (const user of users) {
        const declared = crates.get(user)?.spdxCopyright;
        use(id, text, 'crates', user, declared ? [declared] : []);
      }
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
  for (const pkg of packages) {
    const user = `${pkg.name} ${pkg.version}`;
    if (pkg.text) {
      use(pkg.licence, pkg.text, 'npm', user);
      continue;
    }
    // No licence file: the standard text of each licence it names, with the
    // author its package.json gives.
    const ids = pkg.licence
      .split(/[\s()]+/)
      .filter((id) => id && !['AND', 'OR', 'WITH'].includes(id))
      .filter((id) => existsSync(join(ROOT, 'LICENSES', `${id}.txt`)));
    if (ids.length === 0) {
      throw new Refusal(
        `${user} ships no licence text, and LICENSES/ has none for ${pkg.licence}.`
      );
    }
    const extra = [
      pkg.author
        ? `${pkg.author} (its package.json; it ships no licence file)`
        : '(it ships no licence file)'
    ];
    for (const id of ids) {
      const text = readFileSync(join(ROOT, 'LICENSES', `${id}.txt`), 'utf8');
      use(id, text, 'npm', user, extra, false);
    }
  }

  withLlvmException(texts, crates);

  section(out, `${letter}. LICENCES OF THE LIBRARIES`);
  out.push(
    fill(
      'Each licence text the libraries above carry, once. Above each text are the crates and packages under it, with the copyright lines their own copies of the text give.'
    ),
    ''
  );
  const order = (map) => [...map].sort(([a], [b]) => a.localeCompare(b));
  const users = (map) =>
    order(map).map(([user, holders]) =>
      fill(
        holders.length ? `${user}: ${holders.join('; ')}` : user,
        '  ',
        '      '
      )
    );
  for (const entry of [...texts.values()].sort(
    (a, b) =>
      a.id.localeCompare(b.id) ||
      order(new Map([...a.crates, ...a.npm]))[0][0].localeCompare(
        order(new Map([...b.crates, ...b.npm]))[0][0]
      )
  )) {
    out.push(SUB, entry.id, SUB);
    if (entry.crates.size) out.push('Crates:', ...users(entry.crates));
    if (entry.npm.size) out.push('npm packages:', ...users(entry.npm));
    out.push('', entry.body, '');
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
  section(out, `${next}. NOTICE FILES OF THE LIBRARIES`);
  for (const [user, notice] of [...notices].sort(([a], [b]) =>
    a.localeCompare(b)
  )) {
    out.push(
      SUB,
      user,
      SUB,
      strip(
        lines(notice)
          .map((line) => line.trimEnd())
          .join('\n')
      ),
      ''
    );
  }
}

const LLVM_EXCEPTION = /LLVM Exceptions to the Apache 2\.0 License/;

/**
 * Crates under `Apache-2.0 WITH LLVM-exception` that ship no licence file
 * get the Apache text alone from cargo-about. Move them to a text that
 * carries the exception, which another crate ships.
 */
function withLlvmException(texts, crates) {
  const full = [...texts.values()].find((entry) =>
    LLVM_EXCEPTION.test(entry.body)
  );
  if (full) full.id = 'Apache-2.0 WITH LLVM-exception';
  for (const entry of texts.values()) {
    // Only the Apache text alone: a crate's other licences keep their texts.
    if (entry === full || !/^Apache License/.test(entry.body.trim())) continue;
    if (LLVM_EXCEPTION.test(entry.body)) continue;
    for (const [user, holders] of entry.crates) {
      const licences = crates.get(user)?.licences ?? [];
      if (!licences.includes('Apache-2.0 WITH LLVM-exception')) continue;
      if (!full) {
        throw new Refusal(
          `${user} is under the LLVM exception, and no crate ships its text.`
        );
      }
      full.crates.set(user, [
        ...new Set([...(full.crates.get(user) ?? []), ...holders])
      ]);
      entry.crates.delete(user);
    }
  }
  for (const [key, entry] of texts) {
    if (!entry.crates.size && !entry.npm.size) texts.delete(key);
  }
}

function crateLists(out, builds) {
  for (const build of builds) {
    out.push(`${build.title}:`, '');
    for (const krate of [...build.crates].sort(
      (a, b) =>
        a.name.localeCompare(b.name) || a.version.localeCompare(b.version)
    )) {
      const c = krate.vendored ? VENDORED[krate.name] : null;
      const vendored = c
        ? `; ${c.what}: ${c.licence}${c.usedUnder ? `, used under ${c.usedUnder}` : ''}`
        : '';
      const offered = [...krate.licences, ...(c?.licence.split(' ') ?? [])];
      const source = offered.some((id) => SOURCE_OFFERED.includes(id))
        ? `; source: https://crates.io/crates/${krate.name}/${krate.version}`
        : '';
      out.push(
        `  ${krate.name} ${krate.version} (${krate.licences.join(' AND ')}${vendored}${source})`
      );
    }
    out.push('');
  }
}

const finish = (hand, out) => `${hand}${out.join('\n').replace(/\n+$/, '')}\n`;

function appNotices() {
  const hand = handPart('app');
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

  const out = [];
  section(out, FIRST.app);
  out.push(
    fill(
      'The Rust crates each build is compiled from, with the licence each is used under. Section L gives their licence texts. Where a licence asks that the source be available, the line names the crates.io page of that version, where its source can be downloaded.'
    ),
    ''
  );
  crateLists(out, crates.builds);
  section(out, '4. NPM PACKAGES [all]');
  out.push(
    fill(
      "The npm packages bundled into the app's JavaScript, with the licence each states. Section L gives their licence texts. A package that comes inside another's prebuilt bundle is named with it; its version is the one installed with the source, and the bundle may carry another."
    ),
    ''
  );
  for (const pkg of [...packages].sort(
    (a, b) =>
      a.name.localeCompare(b.name) ||
      a.version.localeCompare(b.version) ||
      (a.inside ?? '').localeCompare(b.inside ?? '')
  )) {
    const inside = pkg.inside ? `, inside ${pkg.inside}` : '';
    out.push(`  ${pkg.name} ${pkg.version} (${pkg.licence}${inside})`);
  }
  out.push('');
  libraryTexts(out, 'L', crates.builds, packages);
  return finish(hand, out);
}

function serverNotices() {
  const hand = handPart('server');
  const crates = readCollected(
    '.output/notices/crates-server.json',
    LOCKFILES.server,
    'Run `node scripts/notices/generate.mjs crates server`.'
  );
  const out = [];
  section(out, FIRST.server);
  crateLists(out, crates.builds);
  libraryTexts(out, 'A', crates.builds, []);
  return finish(hand, out);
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
    const old = existsSync(path)
      ? readFileSync(path, 'utf8').replace(/\r\n/g, '\n')
      : '';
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
