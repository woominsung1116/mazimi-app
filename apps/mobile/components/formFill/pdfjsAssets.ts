/**
 * pdf.js 3.11.174 (Apache-2.0, assets/pdfjs/LICENSE) and its Korean character
 * maps, shipped with the app so the PDF renderer makes no network request.
 * The two scripts are byte-identical to the jsDelivr files the renderer used
 * to pin by subresource integrity (scripts/check-form-to-vault.cjs checks the
 * same sha384 values).
 */
import { Asset } from 'expo-asset';
import * as FileSystem from 'expo-file-system/legacy';

export const PDFJS_VERSION = '3.11.174';

/** Character maps pdf.js may ask for (Korean CID fonts); any other name gets none. */
export const PDFJS_CMAPS: Record<string, number> = {
  'Adobe-Korea1-0': require('@/assets/pdfjs/cmaps/Adobe-Korea1-0.bcmap'),
  'Adobe-Korea1-1': require('@/assets/pdfjs/cmaps/Adobe-Korea1-1.bcmap'),
  'Adobe-Korea1-2': require('@/assets/pdfjs/cmaps/Adobe-Korea1-2.bcmap'),
  'Adobe-Korea1-UCS2': require('@/assets/pdfjs/cmaps/Adobe-Korea1-UCS2.bcmap'),
  'KSC-EUC-H': require('@/assets/pdfjs/cmaps/KSC-EUC-H.bcmap'),
  'KSC-EUC-V': require('@/assets/pdfjs/cmaps/KSC-EUC-V.bcmap'),
  'KSC-H': require('@/assets/pdfjs/cmaps/KSC-H.bcmap'),
  'KSC-Johab-H': require('@/assets/pdfjs/cmaps/KSC-Johab-H.bcmap'),
  'KSC-Johab-V': require('@/assets/pdfjs/cmaps/KSC-Johab-V.bcmap'),
  'KSC-V': require('@/assets/pdfjs/cmaps/KSC-V.bcmap'),
  'KSCms-UHC-H': require('@/assets/pdfjs/cmaps/KSCms-UHC-H.bcmap'),
  'KSCms-UHC-HW-H': require('@/assets/pdfjs/cmaps/KSCms-UHC-HW-H.bcmap'),
  'KSCms-UHC-HW-V': require('@/assets/pdfjs/cmaps/KSCms-UHC-HW-V.bcmap'),
  'KSCms-UHC-V': require('@/assets/pdfjs/cmaps/KSCms-UHC-V.bcmap'),
  'KSCpc-EUC-H': require('@/assets/pdfjs/cmaps/KSCpc-EUC-H.bcmap'),
  'KSCpc-EUC-V': require('@/assets/pdfjs/cmaps/KSCpc-EUC-V.bcmap'),
  'UniKS-UCS2-H': require('@/assets/pdfjs/cmaps/UniKS-UCS2-H.bcmap'),
  'UniKS-UCS2-V': require('@/assets/pdfjs/cmaps/UniKS-UCS2-V.bcmap'),
  'UniKS-UTF16-H': require('@/assets/pdfjs/cmaps/UniKS-UTF16-H.bcmap'),
  'UniKS-UTF16-V': require('@/assets/pdfjs/cmaps/UniKS-UTF16-V.bcmap'),
  'UniKS-UTF32-H': require('@/assets/pdfjs/cmaps/UniKS-UTF32-H.bcmap'),
  'UniKS-UTF32-V': require('@/assets/pdfjs/cmaps/UniKS-UTF32-V.bcmap'),
  'UniKS-UTF8-H': require('@/assets/pdfjs/cmaps/UniKS-UTF8-H.bcmap'),
  'UniKS-UTF8-V': require('@/assets/pdfjs/cmaps/UniKS-UTF8-V.bcmap'),
};

async function read(module: number, encoding: 'utf8' | 'base64'): Promise<string> {
  const asset = Asset.fromModule(module);
  await asset.downloadAsync();
  if (!asset.localUri) throw new Error('pdfjs_asset_unavailable');
  return FileSystem.readAsStringAsync(asset.localUri, { encoding: encoding === 'utf8' ? FileSystem.EncodingType.UTF8 : FileSystem.EncodingType.Base64 });
}

let scripts: Promise<{ main: string; worker: string }> | null = null;
/** The pdf.js main and worker scripts as text, read once per app run. */
export function pdfjsScripts(): Promise<{ main: string; worker: string }> {
  scripts ??= Promise.all([read(require('@/assets/pdfjs/pdf.min.pdfjs'), 'utf8'), read(require('@/assets/pdfjs/pdf.worker.min.pdfjs'), 'utf8')])
    .then(([main, worker]) => ({ main, worker }))
    .catch(e => { scripts = null; throw e; });
  return scripts;
}

/** A bundled character map as base64, or null for a name the app does not ship. */
export async function pdfjsCMap(name: unknown): Promise<string | null> {
  if (typeof name !== 'string' || !Object.prototype.hasOwnProperty.call(PDFJS_CMAPS, name)) return null;
  return read(PDFJS_CMAPS[name], 'base64');
}
