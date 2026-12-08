import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const FILES = ['typst.js', 'typst_bg.wasm'];

/**
 * Serve and package the Typst compiler from `.output/typst-wasm`
 * (`pnpm build:typst`). The files go under `typst/<hash>/`, outside Kit's
 * file list, so the service worker does not precache them. A build without
 * them, or with `MINDSTREAM_TYPST_COMPILER=off`, leaves `VITE_TYPST_COMPILER`
 * empty, and Typst stays source only.
 * @returns {import('vite').Plugin}
 */
export function typstCompiler() {
  let ssr = false;
  let directory = '';
  let hash = '';
  return {
    name: 'typst-compiler',
    config(config) {
      directory = join(config.root ?? process.cwd(), '.output/typst-wasm');
      if (
        process.env.MINDSTREAM_TYPST_COMPILER !== 'off' &&
        FILES.every((file) => existsSync(join(directory, file)))
      ) {
        const digest = createHash('sha256');
        for (const file of FILES)
          digest.update(readFileSync(join(directory, file)));
        hash = digest.digest('hex').slice(0, 16);
      }
      const base = (config.base ?? '/').replace(/\/$/, '');
      return {
        define: {
          'import.meta.env.VITE_TYPST_COMPILER': JSON.stringify(
            hash ? `${base}/typst/${hash}/` : ''
          )
        }
      };
    },
    configResolved(config) {
      ssr = Boolean(config.build.ssr);
    },
    configureServer(server) {
      if (!hash) return;
      const base = server.config.base.replace(/\/$/, '');
      server.middlewares.use((request, response, next) => {
        const path = (request.url ?? '').split('?')[0];
        const file = FILES.find(
          (name) => path === `${base}/typst/${hash}/${name}`
        );
        if (!file) return next();
        response.setHeader(
          'Content-Type',
          file.endsWith('.wasm') ? 'application/wasm' : 'text/javascript'
        );
        response.end(readFileSync(join(directory, file)));
      });
    },
    generateBundle() {
      if (ssr || !hash) return;
      for (const file of FILES)
        this.emitFile({
          type: 'asset',
          fileName: `typst/${hash}/${file}`,
          source: readFileSync(join(directory, file))
        });
    }
  };
}
