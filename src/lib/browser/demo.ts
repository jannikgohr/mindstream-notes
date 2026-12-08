import { browserStorageEnabled } from './commands';

export function isBrowserDemo(): boolean {
  return (
    import.meta.env.VITE_BROWSER_DEMO === '1' &&
    typeof window !== 'undefined' &&
    !('__TAURI_INTERNALS__' in window) &&
    browserStorageEnabled()
  );
}

export const DEMO_LINKS = {
  download: 'https://github.com/jannikgohr/mindstream-notes#install',
  selfHosting:
    'https://github.com/jannikgohr/mindstream-notes/blob/main/docs/self-hosting.md'
};
