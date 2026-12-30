/** Messages between a `graph` view and its layout worker. */

/** Each force as a share of its usual strength, and the link length. */
export interface LayoutForces {
  centre: number;
  repel: number;
  link: number;
  linkDistance: number;
}

export const DEFAULT_FORCES: LayoutForces = {
  centre: 1,
  repel: 1,
  link: 1,
  linkDistance: 40
};

/** Past this many nodes a graph is laid out for speed over evenness. */
export const LARGE = 5000;

export type LayoutRequest =
  | {
      type: 'layout';
      version: number;
      /** Per node, by index. A NaN position lets the layout place it. */
      radius: Float32Array;
      x: Float32Array;
      y: Float32Array;
      /** Index pairs. */
      links: Uint32Array;
      /** How hard the layout moves: 1 for a new one, less to adjust one. */
      alpha: number;
      /** Settle before sending the first positions. */
      warmup: boolean;
      forces: LayoutForces;
      /**
       * Let the graph grow over this many milliseconds, a node at a time in
       * index order. `links` are then ordered by the higher of their ends.
       */
      grow?: number;
      /** A 1 for each node that may move; the rest stay. All may without it. */
      free?: Uint8Array;
    }
  | {
      type: 'drag';
      version: number;
      index: number;
      x: number;
      y: number;
      /** As in a layout, from here on. Sent as the drag starts. */
      free?: Uint8Array;
    }
  | { type: 'release'; version: number; index: number };

export interface LayoutPositions {
  version: number;
  /** How many nodes, from the first, are in the layout yet. */
  active: number;
  /** Nothing moves after this until the page asks for it. */
  settled: boolean;
  x: Float32Array<ArrayBuffer>;
  y: Float32Array<ArrayBuffer>;
}

export interface LayoutWorker {
  send(request: LayoutRequest): void;
  stop(): void;
}

export function startLayoutWorker(
  onPositions: (positions: LayoutPositions) => void
): LayoutWorker {
  const worker = new Worker(
    new URL('./graph-layout.worker.ts', import.meta.url),
    { type: 'module' }
  );
  worker.onmessage = (event: MessageEvent<LayoutPositions>) =>
    onPositions(event.data);
  worker.onerror = (event) =>
    console.error('[graph] layout worker failed', event.message);
  return {
    send(request) {
      const transfer =
        request.type === 'layout'
          ? [
              request.radius.buffer,
              request.x.buffer,
              request.y.buffer,
              request.links.buffer
            ]
          : [];
      worker.postMessage(request, { transfer });
    },
    stop: () => worker.terminate()
  };
}
