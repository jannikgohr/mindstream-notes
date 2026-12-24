import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ExcalidrawFile } from '$lib/notes-export/excalidraw';
import { trackDrawingSelection } from '$lib/freeform/drawing-selection';
import {
  freeformExporters,
  freeformSelectionExporters,
  imageExportArgs
} from './freeform';
import { imageOptions } from './image-options.svelte';

const {
  loadNote,
  saveFileExport,
  buildExcalidrawFile,
  exportToBlob,
  exportToSvg
} = vi.hoisted(() => ({
  loadNote: vi.fn(),
  saveFileExport: vi.fn(),
  buildExcalidrawFile: vi.fn(),
  exportToBlob: vi.fn(),
  exportToSvg: vi.fn()
}));
vi.mock('$lib/api', () => ({ loadNote }));
vi.mock('$lib/api/file-export', () => ({ saveFileExport }));
vi.mock('$lib/notes-export/excalidraw', () => ({ buildExcalidrawFile }));
vi.mock('$lib/freeform/asset-path', () => ({}));
vi.mock('@excalidraw/excalidraw', () => ({ exportToBlob, exportToSvg }));

const exporter = (format: string) =>
  freeformExporters.find((entry) => entry.id === `freeform.${format}`)!;
let scene: ExcalidrawFile;

beforeEach(() => {
  vi.resetAllMocks();
  imageOptions.dark = false;
  loadNote.mockResolvedValue({
    id: 'drawing',
    title: 'Sketch: draft',
    note_kind: 'freeform',
    yrs_state: [1, 2, 3]
  });
  scene = {
    type: 'excalidraw',
    version: 2,
    source: 'https://excalidraw.com',
    elements: [
      { id: 'image', type: 'image', fileId: 'stored-image' },
      { id: 'text', type: 'text', isDeleted: false },
      { id: 'deleted', type: 'text', isDeleted: true }
    ],
    appState: {
      viewBackgroundColor: '#eeeeee',
      exportWithDarkMode: true,
      exportBackground: false,
      exportEmbedScene: true
    },
    files: {
      'stored-image': { dataURL: 'data:image/png;base64,iVBORw==' }
    }
  };
  buildExcalidrawFile.mockResolvedValue(scene);
  saveFileExport.mockResolvedValue(true);
  exportToBlob.mockResolvedValue(new Blob([new Uint8Array([137, 80, 78, 71])]));
  exportToSvg.mockResolvedValue({ outerHTML: '<svg><image /></svg>' });
});

describe('freeform exports', () => {
  it('saves an editable scene with embedded files and deleted elements intact', async () => {
    await exporter('excalidraw').run('drawing');
    expect(loadNote).toHaveBeenCalledWith('drawing');
    expect(buildExcalidrawFile).toHaveBeenCalledWith('drawing', [1, 2, 3]);
    expect(saveFileExport).toHaveBeenCalledOnce();
    const file = saveFileExport.mock.calls[0][0];
    expect(file).toMatchObject({
      suggestedName: 'Sketch draft.excalidraw',
      mime: 'application/json',
      extensions: ['excalidraw']
    });
    expect(JSON.parse(new TextDecoder().decode(file.bytes))).toEqual(scene);
    expect(exportToBlob).not.toHaveBeenCalled();
    expect(exportToSvg).not.toHaveBeenCalled();
  });

  it.each(['png', 'svg'])(
    'renders %s with images, a light background and only visible elements',
    async (format) => {
      await exporter(format).run('drawing');
      const renderer = format === 'png' ? exportToBlob : exportToSvg;
      expect(renderer).toHaveBeenCalledWith(
        expect.objectContaining({
          elements: scene.elements.slice(0, 2),
          exportingFrame: null,
          appState: {
            viewBackgroundColor: '#eeeeee',
            exportWithDarkMode: false,
            exportBackground: true,
            exportEmbedScene: false,
            exportScale: 1
          },
          files: scene.files
        })
      );
      expect(saveFileExport).toHaveBeenCalledOnce();
      expect(saveFileExport.mock.calls[0][0]).toMatchObject({
        suggestedName: `Sketch draft.${format}`,
        extensions: [format],
        mime: format === 'png' ? 'image/png' : 'image/svg+xml',
        bytes:
          format === 'png'
            ? new Uint8Array([137, 80, 78, 71])
            : new TextEncoder().encode('<svg><image /></svg>')
      });
      expect(scene.elements).toHaveLength(3);
      expect(scene.appState.exportWithDarkMode).toBe(true);
    }
  );

  it('renders every image dark while the option is on', async () => {
    const untrack = trackDrawingSelection('drawing', () => ['text']);
    imageOptions.dark = true;
    for (const entry of [
      ...freeformExporters.slice(1),
      ...freeformSelectionExporters('drawing')
    ])
      await entry.run('drawing');
    untrack();
    const calls = [...exportToBlob.mock.calls, ...exportToSvg.mock.calls];
    expect(calls).toHaveLength(8);
    for (const [args] of calls)
      expect(args.appState.exportWithDarkMode).toBe(true);
  });

  it('offers PNG at 1x, 2x and 3x', () => {
    expect(freeformExporters.map((entry) => [entry.id, entry.label])).toEqual([
      ['freeform.excalidraw', 'Excalidraw'],
      ['freeform.png', 'PNG'],
      ['freeform.png.2x', 'PNG 2×'],
      ['freeform.png.3x', 'PNG 3×'],
      ['freeform.svg', 'SVG']
    ]);
  });

  it('offers selection exports only while the open drawing has a selection', async () => {
    expect(freeformSelectionExporters('drawing')).toEqual([]);
    let selected: string[] = [];
    const untrack = trackDrawingSelection('drawing', () => selected);
    expect(freeformSelectionExporters('drawing')).toEqual([]);
    selected = ['text'];
    const entries = freeformSelectionExporters('drawing');
    expect(entries.map((entry) => entry.label)).toEqual([
      'Selection as PNG',
      'Selection as PNG 2×',
      'Selection as PNG 3×',
      'Selection as SVG'
    ]);
    expect(freeformSelectionExporters('other')).toEqual([]);

    // The selection seen when the menu opened is what gets exported.
    selected = [];
    await entries[1].run('drawing');
    expect(exportToBlob.mock.calls[0][0].elements).toEqual([scene.elements[1]]);
    untrack();
    selected = ['text'];
    expect(freeformSelectionExporters('drawing')).toEqual([]);
  });

  it('writes a valid empty scene for a new drawing', async () => {
    buildExcalidrawFile.mockResolvedValue(null);
    await exporter('excalidraw').run('drawing');
    const file = saveFileExport.mock.calls[0][0];
    expect(JSON.parse(new TextDecoder().decode(file.bytes))).toEqual({
      type: 'excalidraw',
      version: 2,
      source: 'https://excalidraw.com',
      elements: [],
      appState: {},
      files: {}
    });
  });

  it.each(['excalidraw', 'png', 'svg'])(
    'rejects a different note kind before attempting a %s export',
    async (format) => {
      loadNote.mockResolvedValue({ note_kind: 'markdown' });
      await expect(exporter(format).run('drawing')).rejects.toThrow(
        'only available for freeform notes'
      );
      expect(buildExcalidrawFile).not.toHaveBeenCalled();
      expect(saveFileExport).not.toHaveBeenCalled();
    }
  );

  it.each(['excalidraw', 'png', 'svg'])(
    'does not save an incomplete %s export when scene loading fails',
    async (format) => {
      const error = new Error('Stored image is unavailable');
      buildExcalidrawFile.mockRejectedValue(error);
      await expect(exporter(format).run('drawing')).rejects.toBe(error);
      expect(exportToBlob).not.toHaveBeenCalled();
      expect(exportToSvg).not.toHaveBeenCalled();
      expect(saveFileExport).not.toHaveBeenCalled();
    }
  );

  it.each(['png', 'svg'])(
    'does not save a %s file when rendering fails',
    async (format) => {
      const error = new Error('Rendering failed');
      const renderer = format === 'png' ? exportToBlob : exportToSvg;
      renderer.mockRejectedValue(error);
      await expect(exporter(format).run('drawing')).rejects.toBe(error);
      expect(saveFileExport).not.toHaveBeenCalled();
    }
  );
});

describe('image export arguments', () => {
  const drawing = (elements: object[]): ExcalidrawFile => ({
    type: 'excalidraw',
    version: 2,
    source: 'https://excalidraw.com',
    elements,
    appState: {},
    files: {}
  });
  const ids = (args: { elements: readonly { id: string }[] }) =>
    args.elements.map((element) => element.id);

  it('scales a PNG through its dimensions and leaves SVG at its size', () => {
    const png = imageExportArgs(drawing([]), { format: 'png', scale: 2 });
    expect(png).toMatchObject({
      mimeType: 'image/png',
      appState: { exportScale: 2 }
    });
    expect('getDimensions' in png && png.getDimensions(300, 120)).toEqual({
      width: 600,
      height: 240,
      scale: 2
    });
    const svg = imageExportArgs(drawing([]), { format: 'svg', scale: 1 });
    expect(svg).not.toHaveProperty('getDimensions');
    expect(svg.appState.exportScale).toBe(1);
  });

  it('keeps selected elements with their bound text, in scene order', () => {
    const scene = drawing([
      { id: 'label', type: 'text', containerId: 'box' },
      { id: 'other', type: 'rectangle' },
      { id: 'box', type: 'rectangle' },
      { id: 'arrow', type: 'arrow', isDeleted: true }
    ]);
    const args = imageExportArgs(scene, {
      format: 'png',
      scale: 1,
      selection: ['box', 'arrow']
    });
    expect(ids(args)).toEqual(['label', 'box']);
    expect(args.exportingFrame).toBeNull();
  });

  it('clips to a frame selected alone and keeps its children', () => {
    const scene = drawing([
      { id: 'inside', type: 'ellipse', frameId: 'frame' },
      { id: 'outside', type: 'ellipse' },
      { id: 'frame', type: 'frame' }
    ]);
    const alone = imageExportArgs(scene, {
      format: 'svg',
      scale: 1,
      selection: ['frame']
    });
    expect(ids(alone)).toEqual(['inside', 'frame']);
    expect(alone.exportingFrame).toMatchObject({ id: 'frame' });

    const withOther = imageExportArgs(scene, {
      format: 'svg',
      scale: 1,
      selection: ['frame', 'outside']
    });
    expect(ids(withOther)).toEqual(['inside', 'outside', 'frame']);
    expect(withOther.exportingFrame).toBeNull();
  });
});
