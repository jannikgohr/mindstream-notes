/**
 * What the browser can tell about a server URL as it is typed. Requests go
 * through `fetch`, so an HTTPS page cannot reach a plain-HTTP server unless
 * the browser counts it as this computer. CORS and the Local Network Access
 * prompt only show when a request is sent.
 */
export type DestinationProblem = 'notUrl' | 'mixedContent';

export function destinationProblem(
  value: unknown,
  pageProtocol: string
): DestinationProblem | null {
  if (typeof value !== 'string' || value.trim() === '') return null;
  let url: URL;
  try {
    url = new URL(value.trim());
  } catch {
    return 'notUrl';
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return 'notUrl';
  if (
    pageProtocol === 'https:' &&
    url.protocol === 'http:' &&
    !isLoopback(url.hostname)
  )
    return 'mixedContent';
  return null;
}

function isLoopback(host: string): boolean {
  return (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host === '[::1]' ||
    /^127\.\d+\.\d+\.\d+$/.test(host)
  );
}
