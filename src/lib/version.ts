/** `major.minor.patch`, the shape {@link compareVersions} reads. */
export const SEMVER_RE = /^\d+\.\d+\.\d+$/;

/** `-1`, `0` or `1` comparing two `major.minor.patch` strings numerically. */
export function compareVersions(a: string, b: string): number {
  const pa = a.split('.').map(Number);
  const pb = b.split('.').map(Number);
  for (let i = 0; i < 3; i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d !== 0) return d < 0 ? -1 : 1;
  }
  return 0;
}
