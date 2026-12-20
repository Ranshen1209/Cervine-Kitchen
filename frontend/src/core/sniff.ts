/* Client-side magic-byte sniffing for dropped files (reads at most 8 KiB). */

import { fileExtension } from './format';

export interface SniffResult {
  format: string;
  label: string;
  importable: boolean;
}

export const SNIFF_BYTES = 8192;

export const IMPORT_EXTENSIONS = [
  'zip', 'img', 'bin', 'br', 'zst', 'kdz', 'dz', 'pac', 'dat', 'tar', 'tgz', 'gz', 'lz4', 'xz', 'app', 'nb0', 'ozip',
] as const;

export const IMPORT_FILTERS = [
  { name: 'ROM 与镜像', extensions: [...IMPORT_EXTENSIONS] },
  { name: '全部文件', extensions: ['*'] },
];

function matchAscii(bytes: Uint8Array, offset: number, text: string): boolean {
  if (bytes.length < offset + text.length) return false;
  for (let i = 0; i < text.length; i += 1) {
    if (bytes[offset + i] !== text.charCodeAt(i)) return false;
  }
  return true;
}

function matchBytes(bytes: Uint8Array, offset: number, sig: readonly number[]): boolean {
  if (bytes.length < offset + sig.length) return false;
  return sig.every((b, i) => bytes[offset + i] === b);
}

const BY_EXTENSION: Record<string, Omit<SniffResult, 'importable'>> = {
  zip: { format: 'zip', label: 'ZIP 卡刷包' },
  br: { format: 'br', label: 'Brotli 压缩镜像' },
  dat: { format: 'dat', label: 'DAT 增量镜像' },
  kdz: { format: 'kdz', label: 'LG KDZ 固件' },
  dz: { format: 'kdz', label: 'LG DZ 固件' },
  pac: { format: 'pac', label: 'Spreadtrum PAC 固件' },
  app: { format: 'update_app', label: 'Huawei UPDATE.APP' },
  nb0: { format: 'nb0', label: 'Nokia NB0 固件' },
  ozip: { format: 'ozip', label: 'OPPO OZIP 固件' },
  img: { format: 'raw', label: 'Raw 镜像' },
  bin: { format: 'bin', label: '二进制镜像' },
};

/** Detects common Android image / archive formats from the header bytes. */
export function sniffBytes(bytes: Uint8Array, fileName: string): SniffResult {
  const ext = fileExtension(fileName);
  const importable = (IMPORT_EXTENSIONS as readonly string[]).includes(ext);
  const hit = (format: string, label: string): SniffResult => ({ format, label, importable: true });

  if (matchBytes(bytes, 0, [0x50, 0x4b, 0x03, 0x04]) || matchBytes(bytes, 0, [0x50, 0x4b, 0x05, 0x06])) {
    return hit('zip', 'ZIP 卡刷包');
  }
  if (matchAscii(bytes, 0, 'CrAU')) return hit('payload', 'OTA payload.bin');
  if (matchBytes(bytes, 0, [0x3a, 0xff, 0x26, 0xed])) return hit('sparse', 'Android Sparse 镜像');
  if (matchAscii(bytes, 0, 'ANDROID!')) return hit('boot', 'Android Boot 镜像');
  if (matchAscii(bytes, 0, 'VNDRBOOT')) return hit('vendor_boot', 'Vendor Boot 镜像');
  if (matchAscii(bytes, 0, 'AVB0')) return hit('vbmeta', 'AVB vbmeta 镜像');
  if (matchBytes(bytes, 0, [0xd7, 0xb7, 0xab, 0x1e])) return hit('dtbo', 'DTBO 镜像');
  if (matchBytes(bytes, 0, [0x28, 0xb5, 0x2f, 0xfd])) return hit('zstd', 'Zstandard 压缩数据');
  if (matchBytes(bytes, 0, [0x1f, 0x8b])) return hit('gzip', 'Gzip 压缩数据');
  if (matchBytes(bytes, 0, [0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00])) return hit('xz', 'XZ 压缩数据');
  if (matchBytes(bytes, 0, [0x04, 0x22, 0x4d, 0x18]) || matchBytes(bytes, 0, [0x02, 0x21, 0x4c, 0x18])) {
    return hit('lz4', 'LZ4 压缩数据');
  }
  if (matchBytes(bytes, 0, [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c])) return hit('7z', '7-Zip 压缩包');
  if (matchAscii(bytes, 257, 'ustar')) return hit('tar', 'Tar 归档');
  if (matchAscii(bytes, 512, 'EFI PART')) return hit('gpt', 'GPT 分区表');
  if (matchBytes(bytes, 1024, [0xe2, 0xe1, 0xf5, 0xe0])) return hit('erofs', 'EROFS 文件系统镜像');
  if (matchBytes(bytes, 1024, [0x10, 0x20, 0xf5, 0xf2])) return hit('f2fs', 'F2FS 文件系统镜像');
  if (matchBytes(bytes, 1080, [0x53, 0xef])) return hit('ext4', 'EXT4 文件系统镜像');
  if (matchBytes(bytes, 4096, [0x67, 0x44, 0x6c, 0x61])) return hit('super', 'Super 动态分区镜像');

  const byExt = BY_EXTENSION[ext];
  if (byExt) return { ...byExt, importable };
  return { format: 'unknown', label: '未识别格式', importable };
}
