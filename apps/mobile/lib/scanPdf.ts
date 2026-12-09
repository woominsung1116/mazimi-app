/**
 * lib/scanPdf.ts — 여러 장 찍은 서류를 PDF 한 파일로 묶는다.
 *
 * Loaded only when such a file is saved (the list screens never load pdf-lib).
 * Each page is re-encoded as JPEG when the image tool is available (gallery
 * picks can be PNG or HEIC) and placed on an A4 page. The result goes straight
 * into storeVaultFile from memory; the re-encoded copies are deleted here.
 */
import { PDFDocument } from "pdf-lib";
import * as FileSystem from "expo-file-system/legacy";
import { base64ToBytes } from "./formFill/pdf";

export const MAX_SCAN_PAGES = 10;
const A4 = { width: 595.28, height: 841.89 };
const MARGIN = 18;

let ImageManipulator: any = null;
try { ImageManipulator = require("expo-image-manipulator"); } catch { /* Expo Go without the module */ }

const isPng = (b: Uint8Array) => b.length > 8 && b[0] === 0x89 && b[1] === 0x50 && b[2] === 0x4e && b[3] === 0x47;
const isJpeg = (b: Uint8Array) => b.length > 3 && b[0] === 0xff && b[1] === 0xd8 && b[2] === 0xff;

async function pageBytes(uri: string, made: string[]): Promise<Uint8Array> {
  let source = uri;
  if (ImageManipulator?.manipulateAsync) {
    const out = await ImageManipulator.manipulateAsync(uri, [], { compress: 0.85, format: ImageManipulator.SaveFormat.JPEG });
    made.push(out.uri);
    source = out.uri;
  }
  return base64ToBytes(await FileSystem.readAsStringAsync(source, { encoding: FileSystem.EncodingType.Base64 }));
}

/** Images (in page order) → one PDF. Throws on an unsupported image or more than MAX_SCAN_PAGES pages. */
export async function imagesToPdf(uris: string[]): Promise<Uint8Array> {
  if (!uris.length || uris.length > MAX_SCAN_PAGES) throw new Error("Page count");
  const pdf = await PDFDocument.create();
  const made: string[] = [];
  // pdf-lib embeds the image bytes at save(), so they are zeroed only after it.
  const buffers: Uint8Array[] = [];
  try {
    for (const uri of uris) {
      const bytes = await pageBytes(uri, made);
      buffers.push(bytes);
      const image = isJpeg(bytes) ? await pdf.embedJpg(bytes) : isPng(bytes) ? await pdf.embedPng(bytes) : null;
      if (!image) throw new Error("Unsupported image");
      const scale = Math.min((A4.width - MARGIN * 2) / image.width, (A4.height - MARGIN * 2) / image.height);
      const w = image.width * scale, h = image.height * scale;
      pdf.addPage([A4.width, A4.height]).drawImage(image, { x: (A4.width - w) / 2, y: (A4.height - h) / 2, width: w, height: h });
    }
    return await pdf.save();
  } finally {
    for (const b of buffers) b.fill(0);
    for (const uri of made) await FileSystem.deleteAsync(uri, { idempotent: true }).catch(() => {});
  }
}
