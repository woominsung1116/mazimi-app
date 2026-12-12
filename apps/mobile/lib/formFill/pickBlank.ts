import * as FileSystem from 'expo-file-system/legacy';
import * as DocumentPicker from 'expo-document-picker';
import { discardTempCopies, isAppTempCopy } from '../documentIssuance';
import { base64ToBytes, MAX_TEMPLATE_BYTES } from './pdf';
import { sha256Hex } from './device';
import { inspectBlank } from './localBlank';

export async function pickBlank() {
  const result = await DocumentPicker.getDocumentAsync({
    type: 'application/pdf',
    multiple: false,
    copyToCacheDirectory: true,
  });
  if (result.canceled) return null;
  const uri = result.assets[0].uri;
  if (!isAppTempCopy(uri, FileSystem.cacheDirectory)) throw Error('cache');
  try {
    const file = await FileSystem.getInfoAsync(uri);
    if (!file.exists || file.isDirectory || !file.size || file.size > MAX_TEMPLATE_BYTES) throw Error('size');
    const base64 = await FileSystem.readAsStringAsync(uri, { encoding: FileSystem.EncodingType.Base64 });
    const bytes = base64ToBytes(base64);
    try {
      return { base64, blank: await inspectBlank(bytes, await sha256Hex(bytes)) };
    } finally {
      bytes.fill(0);
    }
  } finally {
    await discardTempCopies([uri], FileSystem);
  }
}
