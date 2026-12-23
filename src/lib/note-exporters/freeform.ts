import type {
  ExcalidrawFrameLikeElement,
  NonDeletedExcalidrawElement
} from '@excalidraw/excalidraw/element/types';
import type { BinaryFiles } from '@excalidraw/excalidraw/types';
import { loadNote } from '$lib/api';
import { drawingSelection } from '$lib/freeform/drawing-selection';
import type { ExcalidrawFile } from '$lib/notes-export/excalidraw';
import { tUiFormat } from '$lib/settings/i18n.svelte';
import { exportFilename, saveExportFile, textFile } from './files';
import { imageOptions } from './image-options.svelte';
import type { NoteExporter } from './types';

export interface ImageChoice {
  format: 'png' | 'svg';
  scale: number;
  dark?: boolean;
  /** Ids selected in the open drawing; absent exports the whole drawing. */
  selection?: readonly string[];
}

interface SceneElement {
  id: string;
  type?: string;
  isDeleted?: boolean;
  containerId?: string | null;
  frameId?: string | null;
}

const IMAGE_CHOICES: ImageChoice[] = [
  { format: 'png', scale: 1 },
  { format: 'png', scale: 2 },
  { format: 'png', scale: 3 },
  { format: 'svg', scale: 1 }
];

export function imageExportArgs(
  scene: ExcalidrawFile,
  { format, scale, dark = false, selection }: ImageChoice
) {
  const visible = (scene.elements as SceneElement[]).filter(
    (element) => !element.isDeleted
  );
  let elements = visible;
  let exportingFrame: SceneElement | null = null;
  if (selection) {
    // Matches Excalidraw's own "selection only": bound text goes with its
    // container, a selected frame brings its children, and a frame selected
    // alone clips the image to itself.
    const ids = new Set(selection);
    const picked = visible.filter(
      (element) => ids.has(element.id) || ids.has(element.containerId ?? '')
    );
    if (
      picked.length === 1 &&
      (picked[0].type === 'frame' || picked[0].type === 'magicframe')
    ) {
      exportingFrame = picked[0];
    }
    elements = visible.filter(
      (element) =>
        ids.has(element.id) ||
        ids.has(element.containerId ?? '') ||
        ids.has(element.frameId ?? '')
    );
  }
  const args = {
    elements: elements as unknown as NonDeletedExcalidrawElement[],
    exportingFrame: exportingFrame as ExcalidrawFrameLikeElement | null,
    appState: {
      ...scene.appState,
      exportBackground: true,
      exportWithDarkMode: dark,
      exportEmbedScene: false,
      exportScale: scale
    },
    files: scene.files as BinaryFiles
  };
  if (format === 'svg') return args;
  return {
    ...args,
    mimeType: 'image/png',
    // exportToBlob ignores appState.exportScale; only this sets the size.
    getDimensions: (width: number, height: number) => ({
      width: width * scale,
      height: height * scale,
      scale
    })
  };
}

async function loadScene(noteId: string): Promise<{
  title: string;
  scene: ExcalidrawFile;
}> {
  const note = await loadNote(noteId);
  if (note.note_kind !== 'freeform')
    throw new Error('This export is only available for freeform notes.');
  await import('$lib/freeform/asset-path');
  const { buildExcalidrawFile } = await import('$lib/notes-export/excalidraw');
  const scene = (await buildExcalidrawFile(note.id, note.yrs_state)) ?? {
    type: 'excalidraw',
    version: 2,
    source: 'https://excalidraw.com',
    elements: [],
    appState: {},
    files: {}
  };
  return { title: note.title, scene };
}

function imageExporter(choice: ImageChoice): NoteExporter {
  const name =
    choice.scale === 1
      ? choice.format.toUpperCase()
      : `${choice.format.toUpperCase()} ${choice.scale}×`;
  return {
    id: `freeform.${choice.selection ? 'selection.' : ''}${choice.format}${
      choice.scale === 1 ? '' : `.${choice.scale}x`
    }`,
    noteKind: 'freeform',
    get label() {
      return choice.selection
        ? tUiFormat('export.label.selectionAs', { format: name })
        : name;
    },
    run: async (noteId) => {
      const { dark } = imageOptions;
      const { title, scene } = await loadScene(noteId);
      const { exportToBlob, exportToSvg } =
        await import('@excalidraw/excalidraw');
      const args = imageExportArgs(scene, {
        ...choice,
        dark
      });
      if (choice.format === 'svg') {
        const svg = await exportToSvg(args);
        await saveExportFile(textFile(title, 'svg', svg.outerHTML));
        return;
      }
      const blob = await exportToBlob(args);
      await saveExportFile({
        name: exportFilename(title, 'png'),
        format: 'png',
        bytes: new Uint8Array(await blob.arrayBuffer())
      });
    }
  };
}

export const freeformExporters: NoteExporter[] = [
  {
    id: 'freeform.excalidraw',
    noteKind: 'freeform',
    label: 'Excalidraw',
    run: async (noteId) => {
      const { title, scene } = await loadScene(noteId);
      await saveExportFile(
        textFile(title, 'excalidraw', JSON.stringify(scene, null, 2))
      );
    }
  },
  ...IMAGE_CHOICES.map(imageExporter)
];

/** Image exports of what is selected in the open drawing, if anything is. */
export function freeformSelectionExporters(noteId: string): NoteExporter[] {
  const selection = drawingSelection(noteId);
  if (selection.length === 0) return [];
  return IMAGE_CHOICES.map((choice) => imageExporter({ ...choice, selection }));
}
