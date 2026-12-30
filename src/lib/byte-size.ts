import { formatNumber } from '$lib/settings/i18n.svelte';

export function formatBytes(n: number): string {
  if (n < 1024) return `${formatNumber(n)} B`;
  if (n < 1024 * 1024) return `${formatNumber(n / 1024, 1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${formatNumber(n / 1024 ** 2, 1)} MB`;
  return `${formatNumber(n / 1024 ** 3, 2)} GB`;
}
