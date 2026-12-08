/**
 * Lists the Web Worker bundles for the service worker to cache.
 *
 * Kit builds `$service-worker`'s `build` from Vite's client manifest, which
 * leaves out the workers and their chunks: the storage worker and the plugin
 * components among them. The list goes into a file named after the build, so
 * a service worker always reads the one of its own version.
 * @returns {import('vite').Plugin}
 */
export function workerFiles() {
  let ssr = false;
  return {
    name: 'worker-files',
    apply: 'build',
    configResolved(config) {
      ssr = Boolean(config.build.ssr);
    },
    generateBundle(_, bundle) {
      if (ssr) return;
      this.emitFile({
        type: 'asset',
        fileName: `_app/immutable/workers/files.${process.env.VITE_APP_BUILD}.json`,
        source: JSON.stringify(
          Object.keys(bundle).filter((file) =>
            file.startsWith('_app/immutable/workers/')
          )
        )
      });
    }
  };
}
