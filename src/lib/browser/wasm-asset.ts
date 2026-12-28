// The build id lets the service worker answer with this build's engine
// after a newer version has taken over.
export function wasmAssetUrl(name: string): string {
  return new URL(
    `${import.meta.env.BASE_URL.replace(/\/$/, '')}/browser-wasm/${name}?v=${import.meta.env.VITE_APP_BUILD}`,
    self.location.origin
  ).href;
}
