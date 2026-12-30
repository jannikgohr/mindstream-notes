<script lang="ts">
  /**
   * The `graph` node of a schema view: notes as a force-directed graph of
   * their links, on a canvas. Drag a note to move it, drag the background (or
   * anywhere with the middle or right button) to pan, scroll to zoom, click
   * a note to send `onSelect`.
   *
   * A finger has no hover, so a tap picks a note, which lights its links as
   * hover does and offers to open it. One finger pans, two zoom, and a note
   * moves once the finger has rested on it.
   *
   * By keyboard, the arrow keys light one note after another, and its name is
   * put in a live region for a screen reader.
   *
   * The layout runs in a worker (see graph-layout.worker.ts); this side only draws: links and
   * nodes with WebGL (see graph-renderer.ts), labels on a 2D canvas above.
   * Without WebGL the 2D canvas draws everything.
   */
  import { untrack } from 'svelte';
  import { Play, Settings2 } from '@lucide/svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadFailed from '$lib/components/LoadFailed.svelte';
  import { Button } from '$lib/components/ui/button';
  import { loadLinksAround, loadNoteLinks } from '$lib/notes/note-relations';
  import { isMobile } from '$lib/platform';
  import { tUi, tUiCount } from '$lib/settings/i18n.svelte';
  import { loadTree, tree } from '$lib/stores/tree.svelte';
  import { notesUnread, pullProgress } from '$lib/sync/pull-progress.svelte';
  import PullFailed from '$lib/sync/PullFailed.svelte';
  import {
    DEFAULT_FORCES,
    LARGE,
    startLayoutWorker,
    type LayoutPositions
  } from './graph-layout';
  import { ALL_LINKS, linkShares, type LinkShares } from './graph-detail';
  import {
    createGraphRenderer,
    NODE_ACCENT,
    NODE_LIT,
    NODE_RING,
    PALETTE_SIZE,
    rgba,
    type GraphRenderer
  } from './graph-renderer';
  import PluginSettingsPanel from './PluginSettingsPanel.svelte';
  import { isArrow, nearestTo, nextNode } from './graph-navigate';
  import {
    changedNodes,
    indexGraph,
    sameLinks,
    type GraphIndex
  } from './schema-graph';
  import { pluginSettingsSectionsFor } from './settings-bridge';
  import { viewText, type ViewAction, type ViewNode } from './view-schema';

  type GraphNode = Extract<ViewNode, { type: 'graph' }>;
  let {
    pluginId,
    node,
    onEvent,
    onAction
  }: {
    /** The plugin whose settings the gear opens. */
    pluginId: string;
    node: GraphNode;
    onEvent: (event: string, value: string) => void;
    onAction: (action: ViewAction) => void;
  } = $props();

  const hintId = $props.id();
  const hasSettings = $derived(pluginSettingsSectionsFor(pluginId).length > 0);
  let settingsOpen = $state(false);

  // Code stores a colour's name; the theme decides its value (see app.css).
  const GROUP_COLOURS = [
    'blue',
    'green',
    'orange',
    'violet',
    'teal',
    'pink',
    'amber',
    'red'
  ];
  const MUTED = -1;
  // How a note stands to the hovered or focused one: 1 that one links to it,
  // 2 it links to that one, 3 both. Each has a colour of GROUP_COLOURS, and
  // 0 is everything else linked, a tag for one.
  const RELATION_COLOURS = [-1, 4, 2, 3];
  const RELATION_LABELS = {
    1: 'graph.linksTo',
    2: 'graph.linkedFrom',
    3: 'graph.linkedBoth'
  } as const;
  const DRAG_THRESHOLD = 4;
  // How far around a note a finger still hits it, and how long it must rest
  // on the note before a drag moves the note rather than the view.
  const TOUCH_SLOP = 16;
  const HOLD_MS = 350;
  // Phones report three and more; past two the extra pixels only cost.
  const MAX_PIXEL_RATIO = 2;
  // A new graph of the whole vault grows into place, oldest note first.
  const growMs = (nodes: number) => Math.min(Math.max(nodes * 40, 800), 6000);
  const stillLife =
    window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false;
  // An update moves only the nodes it changes, up to this share of them. Past
  // it, or once that many came or went bit by bit, the whole graph moves.
  const LOCAL_SHARE = 0.1;
  // Labels drawn at once, biggest nodes first, beyond the hovered note's.
  const MAX_LABELS = 250;
  // How close to the edge the arrow keys go before the view follows.
  const EDGE = 48;
  // Below this many pixels across, a node is drawn as a square: much cheaper
  // than an arc, and the same at that size.
  const DOT_PX = 3;
  // The links a slow device draws a frame, by their length in device pixels.
  // A Galaxy Tab S7 FE keeps 60 fps at this while the layout runs, not at 8e6.
  const LINK_PIXELS = 5e6;

  let canvas = $state<HTMLCanvasElement>();
  let glCanvas = $state<HTMLCanvasElement>();
  let renderer: GraphRenderer | null = null;
  // The renderer still holds the layout before this one, until this one's
  // first positions arrive: new nodes have no place to be drawn at yet.
  let sceneStale = true;
  let width = $state(0);
  let height = $state(0);
  let outgoing = $state(new Map<string, string[]>());
  let linksLoaded = $state(false);
  let empty = $state(false);
  const hasLiveNotes = $derived(
    empty && Object.keys(tree.notesById).some((id) => tree.isLive(id))
  );
  let shownNodes = $state(0);
  let shownLinks = $state(0);
  // The note a tap picked, as the bar at the bottom shows it.
  let picked = $state<{ id: string; label: string } | null>(null);

  // The drawn layout, by node index.
  let ids: string[] = [];
  let indexOf = new Map<string, number>();
  let labels: string[] = [];
  let other = new Uint8Array(0);
  let colour = new Int8Array(0);
  let radius = new Float32Array(0);
  let xs = new Float32Array(0);
  let ys = new Float32Array(0);
  // The layout sends positions slower than the screen redraws on a big
  // graph, so what is drawn glides from one batch to the next: from where
  // the picture was when a batch came, to that batch, over a batch's time.
  let fromX = new Float32Array(0);
  let fromY = new Float32Array(0);
  let toX: Float32Array | undefined;
  let toY: Float32Array | undefined;
  let fromActive = 0;
  let arrived = 0;
  let batchMs = 16;
  let glided = true;
  // A device can be too slow to draw every link of a big graph. One that is,
  // after a run of slow frames while the picture moves, draws only some of
  // them: see `linkDetail`. Phones and tablets do from the start, or each
  // graph would stutter as it grew until that run was over.
  let heavy = isMobile();
  let slowFrames = 0;
  let touchedAt = 0;
  let pairs = new Uint32Array(0);
  // Indexes from the biggest node down, the order labels are drawn in.
  let byRadius = new Uint32Array(0);
  // Indexes by how they're drawn: colour, then disc or ring.
  let buckets: { colour: number; ring: boolean; nodes: Uint32Array }[] = [];
  // Node i is linked to adjacent[offset[i]] up to offset[i + 1], and
  // linksAmong[k] of `pairs` lie among the first k nodes.
  let offset = new Uint32Array(1);
  let adjacent = new Uint32Array(0);
  let linksAmong = new Uint32Array(1);
  // How many nodes, from the first, a growing layout has let in so far.
  let active = 0;
  // Which nodes the layout may move while it has not settled.
  let loose = new Uint8Array(0);
  let settled = true;
  // Nodes that came or went since the whole graph was last laid out.
  let turnover = 0;
  // Which nodes are linked to the hovered one.
  let litNode = new Uint8Array(0);
  let forces = DEFAULT_FORCES;
  let version = 0;
  let hovered = -1;
  // The node the arrow keys are at while the graph has the focus, and the id
  // of the last one, to come back to.
  let cursor = -1;
  let lastCursor: string | undefined;
  // The focus came before there was a node to start at.
  let startWanted = false;
  let announced = $state('');
  let related = new Uint8Array(0);
  // The hovered note's links as index pairs, by the relation of the other end.
  let litLinks: number[][] = [[], [], [], []];
  let legend = $state(false);
  let sentForces = '';
  let camera = { x: 0, y: 0, k: 1 };
  let fittedFocus: string | undefined;
  // The camera follows the layout until the user moves it: positions keep
  // changing while a layout settles, so one fit would frame a stale box.
  let autoFit = true;
  let frame = 0;

  const layout = startLayoutWorker(onPositions);

  $effect(() => {
    if (!glCanvas) return;
    const el = glCanvas;
    const made = createGraphRenderer(el);
    renderer = made;
    sceneStale = true;
    // A lost context draws nothing more: carry on in 2D.
    const onLost = () => {
      renderer = null;
      schedule();
    };
    el.addEventListener('webglcontextlost', onLost);
    return () => {
      el.removeEventListener('webglcontextlost', onLost);
      renderer = null;
      made?.destroy();
    };
  });

  /** Each node's colour and whether it is a ring, lit or the accent. */
  function nodeStyles(): Uint8Array {
    const focus =
      node.focus === undefined ? -1 : (indexOf.get(node.focus) ?? -1);
    const styles = new Uint8Array(ids.length * 2);
    for (let i = 0; i < ids.length; i++) {
      styles[2 * i] = related[i]
        ? RELATION_COLOURS[related[i]]
        : colour[i] === MUTED
          ? PALETTE_SIZE - 2
          : colour[i];
      styles[2 * i + 1] =
        (other[i] ? NODE_RING : 0) |
        (litNode[i] ? NODE_LIT : 0) |
        (i === focus || i === hovered ? NODE_ACCENT : 0);
    }
    return styles;
  }

  /** How every note stands to the one at `centre`: see RELATION_COLOURS. */
  function relationsTo(centre: number) {
    const relation = new Uint8Array(ids.length);
    if (!node.directions || centre < 0) return relation;
    const id = ids[centre];
    for (const target of outgoing.get(id) ?? []) {
      const i = indexOf.get(target);
      if (i !== undefined && i !== centre) relation[i] |= 1;
    }
    for (let e = offset[centre]; e < offset[centre + 1]; e++) {
      const near = adjacent[e];
      if (outgoing.get(ids[near])?.includes(id)) relation[near] |= 2;
    }
    return relation;
  }

  /** Work out what the hovered note lights up, and tell the renderer. */
  function showHover() {
    const focus =
      node.focus === undefined ? -1 : (indexOf.get(node.focus) ?? -1);
    related = relationsTo(hovered >= 0 ? hovered : focus);
    legend = related.some((relation) => relation > 0);
    litLinks = [[], [], [], []];
    litNode = new Uint8Array(ids.length);
    if (hovered >= 0) {
      for (let e = offset[hovered]; e < offset[hovered + 1]; e++) {
        const near = adjacent[e];
        litNode[near] = 1;
        if (near < active) litLinks[related[near]].push(hovered, near);
      }
    }
    if (!renderer || sceneStale) return;
    renderer.setStyles(nodeStyles());
    renderer.setLitLinks(Uint32Array.from(litLinks.flat()));
  }

  /** A group's colour from its name, so it is the same in every view. */
  function groupColour(group: string): number {
    let hash = 0;
    for (let i = 0; i < group.length; i++)
      hash = (hash * 31 + group.charCodeAt(i)) | 0;
    return Math.abs(hash) % GROUP_COLOURS.length;
  }

  function onPositions(positions: LayoutPositions) {
    if (positions.version !== version) return;
    const now = performance.now();
    if (fromX.length !== xs.length) {
      fromX = new Float32Array(xs.length);
      fromY = new Float32Array(xs.length);
    }
    fromX.set(xs);
    fromY.set(ys);
    // The first batch of a layout is drawn as it is, and so is one after a
    // pause: gliding is for a stream of them. A node that was not in the
    // layout yet has nowhere to glide from either.
    const stream = arrived > 0 && now - arrived < 250;
    fromActive = stream ? active : 0;
    batchMs = stream ? Math.max(now - arrived, 8) : 0;
    arrived = now;
    glided = false;
    const grew = positions.active !== active;
    active = positions.active;
    settled = positions.settled;
    toX = positions.x;
    toY = positions.y;
    if (sceneStale) {
      showHover();
      renderer?.setScene({ links: pairs, radius, styles: nodeStyles() });
      sceneStale = false;
      showHover();
    } else if (grew && hovered >= 0) {
      // More of the hovered note's links have both ends in the layout now.
      showHover();
    }
    schedule();
  }

  /**
   * The links to draw on a device that can't draw them all. Where that
   * leaves some out there are too many to follow one by eye, and a sample of
   * a haze reads the same. Zoomed in, they fit the budget and are all drawn.
   * The hovered note's own links are always all drawn.
   */
  function linkDetail(ratio: number): LinkShares {
    if (!heavy) return ALL_LINKS;
    return linkShares(
      pairs,
      2 * linksAmong[active],
      xs,
      ys,
      { width, height, ...camera },
      LINK_PIXELS / ratio
    );
  }

  /** Move what is drawn towards the latest positions; true while under way. */
  function glide(now: number): boolean {
    if (!toX || !toY || glided) return false;
    const t = batchMs ? Math.min((now - arrived) / batchMs, 1) : 1;
    for (let i = 0; i < xs.length; i++) {
      const x = fromX[i];
      const y = fromY[i];
      const jump = t === 1 || i >= fromActive || Number.isNaN(x);
      xs[i] = jump ? toX[i] : x + (toX[i] - x) * t;
      ys[i] = jump ? toY[i] : y + (toY[i] - y) * t;
    }
    renderer?.setPositions(xs, ys);
    glided = t === 1;
    return !glided;
  }

  // A graph around a note reads only the links near it. The whole vault's
  // are read and cached by the host; a redraw only reloads the notes whose
  // `modified` changed. A save has the links read again, but not the plugin
  // run, which takes long in a large vault.
  const focused = $derived(node.focus !== undefined);
  // The view `outgoing` was read around, if any: links near one note draw
  // neither another's graph nor the vault's.
  let linksFor: typeof node | undefined;
  $effect(() => {
    void tree.modifiedVersion;
    const summaries = Object.values(tree.notesById);
    // Read only when focused: the vault's graph needn't reload on a redraw.
    const around = focused ? node : undefined;
    const focus = around?.focus;
    const load =
      focus !== undefined
        ? loadLinksAround(
            focus,
            node.depth,
            node.nodes.map((given) => given.id),
            node.links,
            summaries
          )
        : loadNoteLinks(summaries);
    let cancelled = false;
    void load
      .then((next) => {
        if (cancelled) return;
        if (linksLoaded && linksFor === around && sameLinks(outgoing, next))
          return;
        linksFor = around;
        outgoing = next;
        linksLoaded = true;
      })
      .catch((error) => console.warn('[graph] links failed', error));
    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    const [given, links, titles] = [node, outgoing, tree.notesById];
    // Laying out before the links are in would only be thrown away.
    if (!linksLoaded || linksFor !== (focused ? given : undefined)) return;
    untrack(() =>
      relayout(
        indexGraph(given, links, (id) => Date.parse(titles[id]?.created ?? '')),
        titles
      )
    );
  });

  function createNote() {
    void import('$lib/hotkeys/create-root-note')
      .then(({ createRootNote }) => createRootNote('markdown'))
      .catch((err) => console.error('[graph] failed to create note', err));
  }

  function relayout(graph: GraphIndex, titles: typeof tree.notesById) {
    const previous = indexOf;
    const before = { at: indexOf, offset, adjacent };
    const [oldX, oldY] = [xs, ys];
    const n = graph.nodes.length;
    const nextIds = graph.nodes.map((g) => g.id);
    const nextIndex = new Map(nextIds.map((id, i) => [id, i]));
    const nextPairs = graph.pairs;
    labels = graph.nodes.map((g) => g.label ?? titles[g.id]?.title ?? '');
    // Most redraws come from an edit that changed no link: keep the layout.
    const same =
      nextIds.length === ids.length &&
      nextIds.every((id, i) => id === ids[i]) &&
      nextPairs.length === pairs.length &&
      nextPairs.every((v, i) => v === pairs[i]);
    forces = {
      centre: node.forces?.centre ?? DEFAULT_FORCES.centre,
      repel: node.forces?.repel ?? DEFAULT_FORCES.repel,
      link: node.forces?.link ?? DEFAULT_FORCES.link,
      linkDistance: node.forces?.linkDistance ?? DEFAULT_FORCES.linkDistance
    };
    const sameForces = JSON.stringify(forces) === sentForces;
    sentForces = JSON.stringify(forces);
    // What a node looks like can change while the nodes and links stay.
    other = Uint8Array.from(graph.nodes, (g) =>
      g.label === undefined ? 0 : 1
    );
    colour = Int8Array.from(graph.nodes, (g) =>
      g.group === undefined ? MUTED : groupColour(g.group)
    );
    // One slot per colour, counting the muted one, and per disc or ring.
    const grouped: number[][] = [];
    for (let i = 0; i < n; i++)
      (grouped[2 * (colour[i] - MUTED) + other[i]] ??= []).push(i);
    buckets = [];
    grouped.forEach((members, slot) => {
      buckets.push({
        colour: (slot >> 1) + MUTED,
        ring: slot % 2 === 1,
        nodes: Uint32Array.from(members)
      });
    });
    if (same && sameForces && node.focus === fittedFocus) {
      announce();
      showHover();
      schedule();
      return;
    }
    ({ offset, adjacent, linksAmong } = graph);

    ids = nextIds;
    indexOf = nextIndex;
    radius = Float32Array.from(
      ids,
      (_, i) => 3 + Math.min(Math.sqrt(offset[i + 1] - offset[i]) * 1.5, 9)
    );
    xs = new Float32Array(n).fill(NaN);
    ys = new Float32Array(n).fill(NaN);
    toX = toY = undefined;
    arrived = 0;
    let kept = 0;
    ids.forEach((id, i) => {
      const old = previous.get(id);
      if (old !== undefined) {
        xs[i] = oldX[old];
        ys[i] = oldY[old];
        kept++;
        return;
      }
      // A node new to the view starts beside a node it links to.
      for (let e = offset[i]; e < offset[i + 1]; e++) {
        const j = previous.get(ids[adjacent[e]]);
        if (j === undefined || Number.isNaN(oldX[j])) continue;
        xs[i] = oldX[j] + (Math.random() - 0.5) * 20;
        ys[i] = oldY[j] + (Math.random() - 0.5) * 20;
        break;
      }
    });
    pairs = nextPairs;
    byRadius = Uint32Array.from(ids.keys()).sort(
      (a, b) => radius[b] - radius[a]
    );
    if (cursor >= 0) {
      cursor = nextIndex.get(lastCursor!) ?? -1;
      startWanted = cursor < 0;
    }
    announce();
    hovered = cursor;
    related = new Uint8Array(n);
    litNode = new Uint8Array(n);
    picked = null;
    sceneStale = true;
    empty = n === 0;
    shownNodes = n;
    shownLinks = graph.pairs.length / 2;
    // What an update leaves alone stays where it is, unless the layout was
    // still moving it.
    const free = changedNodes(before, graph);
    if (!settled)
      ids.forEach((id, i) => {
        const old = previous.get(id);
        if (old !== undefined && loose[old]) free[i] = 1;
      });
    const moving = free.reduce((sum, one) => sum + one, 0);
    turnover += n - kept + (previous.size - kept);
    const local =
      sameForces &&
      node.focus === fittedFocus &&
      Math.max(moving, turnover) <= n * LOCAL_SHARE;
    if (!local) {
      free.fill(1);
      turnover = 0;
    }
    loose = free;
    if (kept === 0 || node.focus !== fittedFocus) autoFit = true;

    const grows = kept === 0 && node.focus === undefined && !stillLife;
    if (grows) return replay();
    active = n;
    version++;
    layout.send({
      type: 'layout',
      version,
      radius: radius.slice(),
      x: xs.slice(),
      y: ys.slice(),
      links: pairs.slice(),
      alpha:
        kept === 0
          ? 1
          : local && !moving
            ? 0
            : kept < n || !sameForces
              ? 0.5
              : 0.1,
      warmup: kept === 0,
      forces,
      free: local ? free.slice() : undefined
    });
    settled = false;
    schedule();
  }

  /** Lay the graph out from nothing, a node at a time. */
  function replay() {
    const n = ids.length;
    xs = new Float32Array(n).fill(NaN);
    ys = new Float32Array(n).fill(NaN);
    toX = toY = undefined;
    arrived = 0;
    active = 0;
    loose = new Uint8Array(n).fill(1);
    settled = false;
    turnover = 0;
    autoFit = true;
    picked = null;
    hover(cursor);
    version++;
    layout.send({
      type: 'layout',
      version,
      radius: radius.slice(),
      x: xs.slice(),
      y: ys.slice(),
      links: pairs.slice(),
      alpha: 1,
      warmup: false,
      forces,
      grow: growMs(n)
    });
    schedule();
  }

  /** Zoom and centre on every node, at most to twice the natural size. */
  function fit() {
    if (!autoFit || !width || !height || !ids.length) return;
    let [minX, minY, maxX, maxY] = [Infinity, Infinity, -Infinity, -Infinity];
    for (let i = 0; i < active; i++) {
      if (Number.isNaN(xs[i])) continue;
      minX = Math.min(minX, xs[i]);
      minY = Math.min(minY, ys[i]);
      maxX = Math.max(maxX, xs[i]);
      maxY = Math.max(maxY, ys[i]);
    }
    if (minX === Infinity) return;
    fittedFocus = node.focus;
    const pad = 40;
    const k = Math.min(
      width / (maxX - minX + pad * 2),
      height / (maxY - minY + pad * 2),
      2
    );
    camera = {
      k,
      x: -((minX + maxX) / 2) * k,
      y: -((minY + maxY) / 2) * k
    };
  }

  $effect(() => {
    if (!canvas) return;
    const ratio = Math.min(window.devicePixelRatio || 1, MAX_PIXEL_RATIO);
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(height * ratio);
    if (glCanvas) {
      glCanvas.width = canvas.width;
      glCanvas.height = canvas.height;
    }
    untrack(fit);
    schedule();
  });

  $effect(() => {
    if (!canvas) return;
    const el = canvas;
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  });

  $effect(() => () => {
    layout.stop();
    cancelAnimationFrame(frame);
  });

  function schedule() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      draw();
    });
  }

  function toWorld(sx: number, sy: number) {
    return {
      x: (sx - width / 2 - camera.x) / camera.k,
      y: (sy - height / 2 - camera.y) / camera.k
    };
  }

  /** The node at a point, or the nearest within `slop` screen pixels. */
  function nodeAt(sx: number, sy: number, slop = 4): number {
    const { x, y } = toWorld(sx, sy);
    let best = -1;
    let bestGap = Infinity;
    for (let i = active - 1; i >= 0; i--) {
      const gap = Math.hypot(xs[i] - x, ys[i] - y) - radius[i];
      if (gap <= 0) return i;
      if (gap < bestGap) [best, bestGap] = [i, gap];
    }
    return bestGap <= slop / camera.k ? best : -1;
  }

  function hover(next: number) {
    if (next === hovered) return;
    hovered = next;
    showHover();
    schedule();
  }

  /** Put the cursor's node into words, for a screen reader. */
  function announce() {
    announced =
      cursor < 0
        ? ''
        : tUiCount('graph.node', offset[cursor + 1] - offset[cursor], {
            title: labels[cursor] || tUi('fileTree.fallback.noteTitle')
          });
  }

  function moveCursor(next: number) {
    cursor = next;
    startWanted = false;
    announce();
    hover(next);
    // The ring moves even if the pointer had this node lit already.
    schedule();
    if (next < 0) return;
    lastCursor = ids[next];
    const inside = (at: number, size: number) =>
      Math.min(
        Math.max(at, Math.min(EDGE, size / 2)),
        size - Math.min(EDGE, size / 2)
      );
    const sx = width / 2 + camera.x + xs[next] * camera.k;
    const sy = height / 2 + camera.y + ys[next] * camera.k;
    const [dx, dy] = [inside(sx, width) - sx, inside(sy, height) - sy];
    if (!dx && !dy) return;
    autoFit = false;
    camera.x += dx;
    camera.y += dy;
  }

  function leaveCursor() {
    startWanted = false;
    if (cursor >= 0) moveCursor(-1);
  }

  /** Where the arrow keys start: where they were, or else at the note the
   * graph is around, or else in the middle of the view. */
  function startCursor() {
    const known = [lastCursor, node.focus]
      .map((id) => (id === undefined ? undefined : indexOf.get(id)))
      .find((i) => i !== undefined && i < active && !Number.isNaN(xs[i]));
    const middle = toWorld(width / 2, height / 2);
    const start = known ?? nearestTo(middle.x, middle.y, xs, ys, active);
    if (start >= 0) moveCursor(start);
    else startWanted = true;
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.defaultPrevented) return;
    if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey)
      return;
    if (isArrow(event.key)) {
      if (cursor < 0) startCursor();
      else moveCursor(nextNode(cursor, event.key, xs, ys, active));
    } else if (event.key === 'Enter' && cursor >= 0) {
      if (!event.repeat) onEvent(node.onSelect, ids[cursor]);
    } else if (event.key === 'Escape') {
      canvas!.blur();
    } else return;
    event.preventDefault();
  }

  function pick(index: number) {
    hover(index);
    picked = index < 0 ? null : { id: ids[index], label: labels[index] };
  }

  function openPicked() {
    if (!picked) return;
    const { id } = picked;
    pick(-1);
    onEvent(node.onSelect, id);
  }

  function draw() {
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const now = performance.now();
    const moving = !glided || now - touchedAt < 200;
    const gliding = glide(now);
    // How long until the browser's next frame, asked for before the next draw
    // so its time does not count. That draw may come much later, when
    // something moves again.
    if (moving && !heavy)
      requestAnimationFrame(() => {
        slowFrames = performance.now() - now > 24 ? slowFrames + 1 : 0;
        if (slowFrames > 8) heavy = true;
      });
    if (gliding) schedule();
    fit();
    if (startWanted) startCursor();
    const css = getComputedStyle(canvas);
    const token = (name: string) => css.getPropertyValue(name).trim();
    const fills = GROUP_COLOURS.map((c) => token(`--named-${c}`));
    const muted = token('--muted-foreground');
    const accent = token('--accent-brand');
    const ratio = canvas.width / Math.max(width, 1);
    const shares = linkDetail(ratio);
    const { k } = camera;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    // Fainter the more links there are, or a dense graph is one grey slab.
    const linkAlpha =
      (hovered >= 0 ? 0.15 : 0.6) *
      Math.min(
        1,
        Math.sqrt(20000 / Math.max((pairs.length / 2) * shares.both, 1))
      );
    if (renderer) {
      const palette = new Float32Array(PALETTE_SIZE * 4);
      [...fills, muted, accent].forEach((c, i) => palette.set(rgba(c), i * 4));
      renderer.draw({
        width,
        height,
        ratio,
        x: camera.x,
        y: camera.y,
        k,
        nodes: active,
        linkEnds: 2 * linksAmong[active],
        shares,
        palette,
        link: rgba(token('--border-strong'), linkAlpha),
        litLinks: litLinks.map((run, relation) => ({
          ends: run.length,
          colour: rgba(
            relation ? fills[RELATION_COLOURS[relation]] : accent,
            0.9
          )
        })),
        dimOthers: hovered >= 0
      });
    }
    ctx.setTransform(
      ratio * k,
      0,
      0,
      ratio * k,
      ratio * (width / 2 + camera.x),
      ratio * (height / 2 + camera.y)
    );

    // The world rectangle on screen, a little larger so big nodes at the
    // edge still draw.
    const margin = 20 / k;
    const left = toWorld(0, 0).x - margin;
    const top = toWorld(0, 0).y - margin;
    const right = toWorld(width, height).x + margin;
    const bottom = toWorld(width, height).y + margin;
    const outside = (i: number) =>
      i >= active ||
      !(xs[i] >= left && xs[i] <= right && ys[i] >= top && ys[i] <= bottom);

    const focus =
      node.focus === undefined ? -1 : (indexOf.get(node.focus) ?? -1);
    const lit = hovered >= 0;
    const isLit = (i: number) => i === hovered || litNode[i] === 1;

    if (!renderer) {
      // Links, in one path: one stroke for all of them is what keeps a big
      // graph fast. The hovered note's links go on top in the accent colour.
      ctx.lineWidth = 1 / k;
      ctx.strokeStyle = token('--border-strong');
      ctx.globalAlpha = linkAlpha;
      ctx.beginPath();
      const step = 2 * Math.max(1, Math.round(1 / shares.both));
      for (let p = 0; p < 2 * linksAmong[active]; p += step) {
        const a = pairs[p];
        const b = pairs[p + 1];
        if (Number.isNaN(xs[a]) || Number.isNaN(xs[b])) continue;
        if (
          (xs[a] < left && xs[b] < left) ||
          (xs[a] > right && xs[b] > right) ||
          (ys[a] < top && ys[b] < top) ||
          (ys[a] > bottom && ys[b] > bottom)
        )
          continue;
        if (hovered >= 0 && (a === hovered || b === hovered)) continue;
        ctx.moveTo(xs[a], ys[a]);
        ctx.lineTo(xs[b], ys[b]);
      }
      ctx.stroke();
      litLinks.forEach((run, relation) => {
        if (!run.length) return;
        ctx.globalAlpha = 0.9;
        ctx.strokeStyle = relation ? fills[RELATION_COLOURS[relation]] : accent;
        ctx.beginPath();
        for (let p = 0; p < run.length; p += 2) {
          ctx.moveTo(xs[run[p]], ys[run[p]]);
          ctx.lineTo(xs[run[p + 1]], ys[run[p + 1]]);
        }
        ctx.stroke();
      });

      // Nodes, one path per colour. With a note hovered, the rest are dimmed
      // in a first pass and its neighbourhood drawn at full strength after.
      const pass = (wantLit: boolean, alpha: number) => {
        ctx.globalAlpha = alpha;
        // Tags and the like are rings, so no group colour is mistaken for
        // them.
        for (const bucket of buckets) {
          const { ring } = bucket;
          const style = bucket.colour === MUTED ? muted : fills[bucket.colour];
          {
            ctx.beginPath();
            let any = false;
            for (const i of bucket.nodes) {
              if (i === focus || i === hovered) continue;
              if (lit && isLit(i) !== wantLit) continue;
              if (Number.isNaN(xs[i]) || outside(i)) continue;
              any = true;
              const r = radius[i];
              if (!ring && r * 2 * k < DOT_PX) {
                ctx.rect(xs[i] - r, ys[i] - r, 2 * r, 2 * r);
              } else {
                ctx.moveTo(xs[i] + r, ys[i]);
                ctx.arc(xs[i], ys[i], ring ? r - 1 : r, 0, Math.PI * 2);
              }
            }
            if (!any) continue;
            if (ring) {
              ctx.strokeStyle = style;
              ctx.lineWidth = 2;
              ctx.stroke();
            } else {
              ctx.fillStyle = style;
              ctx.fill();
            }
          }
        }
      };
      if (lit) {
        pass(false, 0.25);
        pass(true, 1);
      } else {
        pass(false, 1);
      }
      related.forEach((relation, i) => {
        if (!relation || Number.isNaN(xs[i]) || i >= active) return;
        ctx.globalAlpha = 1;
        ctx.beginPath();
        ctx.arc(xs[i], ys[i], radius[i], 0, Math.PI * 2);
        ctx.fillStyle = fills[RELATION_COLOURS[relation]];
        ctx.fill();
      });
      for (const i of [focus, hovered]) {
        if (i < 0 || i >= active || Number.isNaN(xs[i])) continue;
        ctx.globalAlpha = 1;
        ctx.beginPath();
        ctx.arc(xs[i], ys[i], radius[i], 0, Math.PI * 2);
        ctx.fillStyle = accent;
        ctx.fill();
      }
    }

    // Labels in screen pixels, so they stay readable at any zoom. They fade
    // in as you zoom, biggest nodes first; the hovered note, its neighbours
    // and the focus always show.
    const zoomAlpha = Math.min(Math.max((k - 0.9) / 0.6, 0), 1);
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.font = `11px ${css.fontFamily}`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    const foreground = token('--foreground');
    const backdrop = token('--background');
    ctx.fillStyle = foreground;
    // `plate` puts the name on a patch of background, to read over the
    // names and links under it.
    const label = (i: number, alpha: number, plate = false) => {
      if (!labels[i] || Number.isNaN(xs[i]) || outside(i)) return;
      const sx = width / 2 + camera.x + xs[i] * k;
      const gap = i === cursor ? 9 : 3;
      const sy = height / 2 + camera.y + (ys[i] + radius[i]) * k + gap;
      if (plate) {
        const wide = Math.min(ctx.measureText(labels[i]).width, 160) + 8;
        ctx.globalAlpha = 0.85;
        ctx.fillStyle = backdrop;
        ctx.beginPath();
        ctx.roundRect(sx - wide / 2, sy - 2, wide, 15, 4);
        ctx.fill();
        ctx.fillStyle = foreground;
      }
      ctx.globalAlpha = alpha;
      ctx.fillText(labels[i], sx, sy, 160);
    };
    if (zoomAlpha > 0) {
      let drawn = 0;
      for (let r = 0; r < byRadius.length && drawn < MAX_LABELS; r++) {
        const i = byRadius[r];
        if (i === focus || isLit(i) || Number.isNaN(xs[i]) || outside(i))
          continue;
        label(i, lit ? zoomAlpha * 0.25 : zoomAlpha);
        drawn++;
      }
    }
    if (cursor >= 0 && cursor < active) {
      ctx.globalAlpha = 1;
      ctx.beginPath();
      ctx.arc(
        width / 2 + camera.x + xs[cursor] * k,
        height / 2 + camera.y + ys[cursor] * k,
        Math.max(radius[cursor] * k, 3) + 4,
        0,
        Math.PI * 2
      );
      // Two tones, so it shows on nodes and links of any colour.
      ctx.lineWidth = 5;
      ctx.strokeStyle = backdrop;
      ctx.stroke();
      ctx.lineWidth = 2.5;
      ctx.strokeStyle = foreground;
      ctx.stroke();
    }
    if (focus >= 0) label(focus, 1);
    if (hovered >= 0) {
      for (let e = offset[hovered]; e < offset[hovered + 1]; e++)
        label(adjacent[e], 1, true);
      label(hovered, 1, true);
    }
    ctx.globalAlpha = 1;
  }

  // Fingers on the canvas, and the two-finger gesture's last reading.
  let touches: { id: number; sx: number; sy: number }[] = [];
  let pinch: { gap: number; sx: number; sy: number } | undefined;

  function pinchReading() {
    const [a, b] = touches;
    return {
      gap: Math.max(Math.hypot(a.sx - b.sx, a.sy - b.sy), 1),
      sx: (a.sx + b.sx) / 2,
      sy: (a.sy + b.sy) / 2
    };
  }

  function zoomAt(sx: number, sy: number, k: number) {
    const before = toWorld(sx, sy);
    camera.k = Math.min(Math.max(k, 0.02), 8);
    camera.x = sx - width / 2 - before.x * camera.k;
    camera.y = sy - height / 2 - before.y * camera.k;
  }

  /**
   * Which nodes move with a dragged one. A large graph does not come to rest
   * as evenly as a small one: stirred as a whole it would drift further than
   * the drag went, so there it is only the nodes linked to the dragged one.
   * One still being laid out as a whole goes on moving, or it would freeze
   * unfinished.
   */
  function loosen(target: number): Uint8Array {
    if (ids.length <= LARGE) loose.fill(1);
    else {
      if (settled || loose.includes(0)) loose.fill(0);
      loose[target] = 1;
      for (let e = offset[target]; e < offset[target + 1]; e++)
        loose[adjacent[e]] = 1;
    }
    settled = false;
    return loose.slice();
  }

  function endDrag() {
    if (!drag) return;
    if (drag.moved && drag.target >= 0)
      layout.send({
        type: 'release',
        version: drag.version,
        index: drag.target
      });
    drag = undefined;
  }

  let drag:
    | {
        touch: boolean;
        at: number;
        target: number;
        startX: number;
        startY: number;
        moved: boolean;
        camX: number;
        camY: number;
        version: number;
      }
    | undefined;

  function local(event: PointerEvent | WheelEvent) {
    const rect = canvas!.getBoundingClientRect();
    return { sx: event.clientX - rect.left, sy: event.clientY - rect.top };
  }

  function onPointerDown(event: PointerEvent) {
    const { sx, sy } = local(event);
    const touch = event.pointerType === 'touch';
    leaveCursor();
    if (touch) {
      touches.push({ id: event.pointerId, sx, sy });
      canvas!.setPointerCapture(event.pointerId);
      if (touches.length === 2) {
        endDrag();
        pinch = pinchReading();
        autoFit = false;
      }
      if (touches.length > 1) return;
    }
    if (drag || event.button > 2) return;
    // The middle and right buttons move the view wherever they go down.
    canvas!.setPointerCapture(event.pointerId);
    drag = {
      touch,
      at: performance.now(),
      target:
        event.button === 0
          ? nodeAt(sx, sy, touch ? TOUCH_SLOP : undefined)
          : -1,
      startX: sx,
      startY: sy,
      moved: false,
      camX: camera.x,
      camY: camera.y,
      version
    };
  }

  function onPointerMove(event: PointerEvent) {
    const { sx, sy } = local(event);
    const finger = touches.find((touch) => touch.id === event.pointerId);
    if (finger) Object.assign(finger, { sx, sy });
    if (pinch && touches.length === 2) {
      const next = pinchReading();
      camera.x += next.sx - pinch.sx;
      camera.y += next.sy - pinch.sy;
      zoomAt(next.sx, next.sy, (camera.k * next.gap) / pinch.gap);
      pinch = next;
      touchedAt = performance.now();
      schedule();
      return;
    }
    if (!drag) {
      if (event.pointerType === 'touch') return;
      const next = nodeAt(sx, sy);
      canvas!.style.cursor = next >= 0 ? 'pointer' : 'grab';
      hover(next >= 0 ? next : cursor);
      return;
    }
    const dx = sx - drag.startX;
    const dy = sy - drag.startY;
    if (!drag.moved && Math.hypot(dx, dy) < DRAG_THRESHOLD) return;
    // A finger that moves off at once is moving the view, not the note.
    if (
      !drag.moved &&
      drag.touch &&
      drag.target >= 0 &&
      performance.now() - drag.at < HOLD_MS
    )
      drag.target = -1;
    const starts = !drag.moved;
    drag.moved = true;
    autoFit = false;
    touchedAt = performance.now();
    if (drag.target < 0) {
      camera.x = drag.camX + dx;
      camera.y = drag.camY + dy;
      canvas!.style.cursor = 'grabbing';
      schedule();
    } else {
      const { x, y } = toWorld(sx, sy);
      layout.send({
        type: 'drag',
        version: drag.version,
        index: drag.target,
        x,
        y,
        free:
          starts && drag.version === version ? loosen(drag.target) : undefined
      });
    }
  }

  function onPointerUp(event: PointerEvent) {
    // A finger left over from a pinch carries nothing on: the view would
    // jump to it.
    const fingers = touches.length;
    touches = touches.filter((touch) => touch.id !== event.pointerId);
    if (touches.length < fingers && pinch) {
      if (touches.length === 0) pinch = undefined;
      return;
    }
    if (!drag) return;
    const { target, moved, touch } = drag;
    const current = drag.version === version;
    canvas!.releasePointerCapture(event.pointerId);
    canvas!.style.cursor = hovered >= 0 ? 'pointer' : 'grab';
    endDrag();
    if (moved || !current || event.type === 'pointercancel') return;
    if (touch) pick(target);
    else if (target >= 0) onEvent(node.onSelect, ids[target]);
  }

  function onPointerLeave(event: PointerEvent) {
    // A lifted finger leaves too, and what it picked stays picked.
    if (drag || event.pointerType === 'touch') return;
    hover(cursor);
  }

  function onWheel(event: WheelEvent) {
    event.preventDefault();
    const { sx, sy } = local(event);
    // A mouse set to scroll by lines reports lines, and a trackpad pinch
    // arrives as a ctrl+wheel with small deltas.
    const delta = event.deltaY * (event.deltaMode === 1 ? 16 : 1);
    const rate = event.ctrlKey ? 0.01 : 0.002;
    autoFit = false;
    touchedAt = performance.now();
    zoomAt(sx, sy, camera.k * Math.exp(-delta * rate));
    schedule();
  }
</script>

<div
  bind:clientWidth={width}
  bind:clientHeight={height}
  class="relative min-h-60 flex-1 overflow-hidden"
  data-graph-state={linksLoaded ? 'ready' : 'loading'}
  data-graph-nodes={shownNodes}
  data-graph-links={shownLinks}
>
  <canvas
    bind:this={glCanvas}
    class="pointer-events-none absolute inset-0 size-full"
  ></canvas>
  <!-- svelte-ignore a11y_no_interactive_element_to_noninteractive_role -->
  <canvas
    bind:this={canvas}
    class="absolute inset-0 size-full cursor-grab touch-none focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
    role="application"
    aria-label={tUi('graph.label')}
    aria-describedby={hintId}
    tabindex={empty ? -1 : 0}
    onfocus={() => {
      if (canvas!.matches(':focus-visible')) startCursor();
    }}
    onblur={leaveCursor}
    onkeydown={onKeyDown}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    onpointerleave={onPointerLeave}
    onmousedown={(event) => {
      // Or the middle button starts the browser's own scrolling.
      if (event.button === 1) event.preventDefault();
    }}
    oncontextmenu={(event) => event.preventDefault()}
  ></canvas>
  <p id={hintId} class="sr-only">{tUi('graph.keys')}</p>
  <p class="sr-only" aria-live="polite">{announced}</p>
  <div
    class="pointer-events-none absolute left-1 top-1 flex max-w-[calc(100%-5rem)] flex-col items-start gap-2"
  >
    {#if node.action}
      {@const action = node.action}
      <Button
        variant="outline"
        size="sm"
        class="pointer-events-auto h-8 max-w-full bg-surface-1 text-xs"
        onclick={() => onAction(action.on)}
      >
        <span class="truncate">{viewText(pluginId, action.label)}</span>
      </Button>
    {/if}
    {#if legend}
      <ul class="ml-1 flex flex-col gap-0.5 text-[11px] text-muted-foreground">
        {#each [1, 2, 3] as const as relation (relation)}
          <li class="flex items-center gap-1.5">
            <span
              class="size-2 rounded-full"
              style="background: var(--named-{GROUP_COLOURS[
                RELATION_COLOURS[relation]
              ]})"
            ></span>
            {tUi(RELATION_LABELS[relation])}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
  {#if empty}
    <div
      class="pointer-events-none absolute inset-0 flex items-center justify-center px-4"
    >
      {#if hasLiveNotes}
        <EmptyState
          class="pointer-events-auto max-w-xs"
          message={tUi(focused ? 'graph.focusMissing' : 'graph.allHidden')}
          actions={hasSettings
            ? [
                {
                  label: tUi('graph.settings'),
                  run: () => (settingsOpen = true)
                }
              ]
            : []}
        />
      {:else if tree.error}
        <LoadFailed
          class="pointer-events-auto max-w-xs items-center text-center"
          message={`${tUi('fileTree.error')}: ${tree.error}`}
          onRetry={() => void loadTree()}
          busy={tree.loading}
        />
      {:else if tree.ready && pullProgress.failed}
        <PullFailed
          class="pointer-events-auto max-w-xs items-center text-center"
        />
      {:else if tree.ready}
        {@const unread = notesUnread()}
        <EmptyState
          class="pointer-events-auto max-w-xs"
          title={unread === null ? tUi('graph.empty') : undefined}
          message={unread ?? tUi('graph.empty.hint')}
          actions={unread === null
            ? [{ label: tUi('fileTree.newNote'), run: createNote }]
            : []}
        />
      {/if}
    </div>
  {:else}
    <Button
      variant="ghost"
      size="icon"
      class="absolute top-1 size-8 text-muted-foreground {hasSettings
        ? 'right-9'
        : 'right-1'}"
      title={tUi('graph.replay')}
      aria-label={tUi('graph.replay')}
      onclick={replay}
    >
      <Play class="size-4" />
    </Button>
  {/if}
  {#if hasSettings}
    <Button
      variant="ghost"
      size="icon"
      class="absolute right-1 top-1 size-8 text-muted-foreground"
      title={tUi('graph.settings')}
      aria-label={tUi('graph.settings')}
      aria-expanded={settingsOpen}
      onclick={() => (settingsOpen = !settingsOpen)}
    >
      <Settings2 class="size-4" />
    </Button>
    {#if settingsOpen}
      <div
        class="themed-scrollbar absolute right-1 top-10 max-h-[calc(100%-2.75rem)] w-72 max-w-[calc(100%-0.5rem)] overflow-y-auto rounded-lg border border-border bg-surface-1 p-3 shadow-overlay"
      >
        <PluginSettingsPanel {pluginId} />
      </div>
    {/if}
  {/if}
  {#if picked}
    <div
      class="absolute inset-x-2 bottom-2 flex items-center gap-2 rounded-lg border border-border bg-surface-1 py-1.5 pl-3 pr-1.5 shadow-overlay"
    >
      <span class="min-w-0 flex-1 truncate text-sm">{picked.label}</span>
      <Button size="sm" onclick={openPicked}>{tUi('graph.open')}</Button>
    </div>
  {/if}
</div>
