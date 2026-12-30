import { getDataURL } from '@excalidraw/excalidraw';
import type { DataURL } from '@excalidraw/excalidraw/types';

/** Excalidraw scales a picture down to this many pixels on its longer side. */
const MAX_SIDE = 1440;

export interface ReadPicture {
  dataURL: DataURL;
  mimeType: string;
  width: number;
  height: number;
}

async function scaledDown(
  image: HTMLImageElement,
  width: number,
  height: number,
  type: string
): Promise<Blob> {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  canvas.getContext('2d')?.drawImage(image, 0, 0, width, height);
  const blob = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob(resolve, type)
  );
  if (!blob) throw new Error('the picture could not be scaled down');
  return blob;
}

/** Reads a picture the way Excalidraw does when one is pasted. */
export async function readPicture(file: File): Promise<ReadPicture> {
  const url = URL.createObjectURL(file);
  try {
    const image = new Image();
    image.src = url;
    await image.decode();
    const { naturalWidth, naturalHeight } = image;
    const scale =
      file.type === 'image/svg+xml'
        ? 1
        : Math.min(1, MAX_SIDE / Math.max(naturalWidth, naturalHeight));
    const width = Math.round(naturalWidth * scale);
    const height = Math.round(naturalHeight * scale);
    const bytes =
      scale === 1 ? file : await scaledDown(image, width, height, file.type);
    return {
      dataURL: await getDataURL(bytes),
      mimeType: bytes.type,
      width,
      height
    };
  } finally {
    URL.revokeObjectURL(url);
  }
}

/** The size and place Excalidraw gives a picture: around the middle of its
 *  placeholder, and at most half as high as the canvas. */
export function pictureBounds(
  placeholder: { x: number; y: number; width: number; height: number },
  picture: { width: number; height: number },
  view: { height: number; zoom: number }
) {
  const height = Math.min(
    picture.height,
    Math.max(view.height - 120, 160),
    Math.floor(view.height * 0.5) / view.zoom
  );
  const width = height * (picture.width / picture.height);
  return {
    x: placeholder.x + (placeholder.width - width) / 2,
    y: placeholder.y + (placeholder.height - height) / 2,
    width,
    height
  };
}
