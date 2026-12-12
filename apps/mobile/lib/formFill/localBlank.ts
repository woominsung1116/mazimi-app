import { PDFDocument, PDFName } from 'pdf-lib';
import { base64ToBytes, importAcroForm, MAX_TEMPLATE_BYTES } from './pdf';
import { defaultTypeFor, KIND_LABELS, type FormTemplate, type TemplateField } from './fields';

export const tools = [
  'text',
  'name',
  'phone',
  'email',
  'address',
  'school',
  'major',
  'application_date',
  'check',
  'signature',
] as const;
export type Tool = (typeof tools)[number];
export const toolName = (tool: Tool) =>
  tool === 'text' ? '직접 입력' : tool === 'check' ? '체크' : KIND_LABELS[tool];
type Size = { width: number; height: number };
type Preview = Size & { uri: string };
export type LocalBlank = { sizes: Size[]; template: FormTemplate };

// A file the user picked is never a verified resource. Recover only structure,
// not existing values. Never carry the original PDF's actions into the export.
export async function inspectBlank(bytes: Uint8Array, hash: string): Promise<LocalBlank> {
  if (bytes.length > MAX_TEMPLATE_BYTES || String.fromCharCode(...bytes.slice(0, 5)) !== '%PDF-')
    throw Error('pdf');
  const doc = await PDFDocument.load(bytes, { updateMetadata: false });
  const pages = doc.getPages();
  if (!pages.length || pages.length > 10 || doc.catalog.getAcroForm()?.dict.has(PDFName.of('XFA')))
    throw Error('size');
  const sizes = pages.map((p) => {
    const { width, height } = p.getCropBox();
    if (
      p.getRotation().angle !== 0 ||
      ![width, height].every((n) => n >= 100 && n <= 1600) ||
      width / height < 0.45 ||
      width / height > 2
    )
      throw Error('page');
    return { width, height };
  });
  const embedded = doc.catalog.getAcroForm() ? importAcroForm(doc, hash) : null;
  const fields = embedded?.fields ?? [];
  if (fields.length > 150 || fields.some((f) => /[\u0000-\u001f\u202a-\u202e\u2066-\u2069]/.test(f.label)))
    throw Error('fields');
  return {
    sizes,
    template: {
      version: 1,
      content_hash: hash,
      page_count: pages.length,
      fields,
      groups: embedded?.groups,
      source: 'device',
    },
  };
}

// A new, image-only PDF. No attachments, scripts, permissions or original
// document metadata are copied. Preserve printed size including crop boxes.
export async function safeCopy(blank: LocalBlank, pages: Preview[]) {
  if (pages.length !== blank.sizes.length) throw Error('missing');
  const result = await PDFDocument.create();
  let total = 0;
  for (const [i, s] of blank.sizes.entries()) {
    const img = pages[i];
    if (
      !img?.uri.startsWith('data:image/jpeg;base64,') ||
      (total += img.uri.length) > 20_000_000 ||
      Math.abs(img.width / img.height - s.width / s.height) > 0.01
    )
      throw Error('preview');
    const image = await result.embedJpg(base64ToBytes(img.uri.slice(img.uri.indexOf(',') + 1)));
    if (image.width !== img.width || image.height !== img.height) throw Error('image');
    result.addPage([s.width, s.height]).drawImage(image, { x: 0, y: 0, ...s });
  }
  return result.save();
}

export function placeField(
  template: FormTemplate,
  tool: Tool,
  page: number,
  x: number,
  y: number,
): TemplateField | null {
  if (
    template.source !== 'device' ||
    !tools.includes(tool) ||
    template.fields.length >= 150 ||
    !Number.isInteger(page) ||
    page < 0 ||
    page >= template.page_count ||
    ![x, y].every((n) => n >= 0 && n <= 1)
  )
    return null;
  const mapping = tool === 'text' || tool === 'check' ? null : tool;
  const w =
    tool === 'check' ? 0.034 : tool === 'address' ? 0.55 : tool === 'name' || tool === 'signature' ? 0.15 : 0.28;
  const h = tool === 'signature' ? 0.055 : 0.027;
  const rect = { x: Math.min(1 - w, Math.max(0, x - w / 2)), y: Math.min(1 - h, Math.max(0, y - h / 2)), w, h };
  if (
    template.fields.some(
      (f) =>
        f.page === page &&
        rect.x < f.rect.x + f.rect.w &&
        rect.x + w > f.rect.x &&
        rect.y < f.rect.y + f.rect.h &&
        rect.y + h > f.rect.y,
    )
  )
    return null;
  return {
    id: 'local-' + template.fields.length,
    page,
    rect,
    type: tool === 'check' ? 'checkbox' : defaultTypeFor(mapping),
    label: toolName(tool),
    mapping,
    required: false,
  };
}
