import { alignUp, GiB, KiB, MiB, toHex } from './format';
import type { ByteCalcResponse, ByteUnit } from './types';

export interface ByteUnitDef {
  id: ByteUnit;
  label: string;
  factor: number;
}

export const BYTE_UNITS: readonly ByteUnitDef[] = [
  { id: 'B', label: 'B', factor: 1 },
  { id: 'KB', label: 'KB', factor: 1000 },
  { id: 'MB', label: 'MB', factor: 1000 ** 2 },
  { id: 'GB', label: 'GB', factor: 1000 ** 3 },
  { id: 'KiB', label: 'KiB', factor: KiB },
  { id: 'MiB', label: 'MiB', factor: MiB },
  { id: 'GiB', label: 'GiB', factor: GiB },
  { id: 'sectors512', label: '512B 扇区', factor: 512 },
  { id: 'blocks4k', label: '4K 块', factor: 4096 },
];

export function isByteUnit(value: string): value is ByteUnit {
  return BYTE_UNITS.some((u) => u.id === value);
}

/** Parses decimal, scientific, grouped ("1,024" / "1_024") and hexadecimal ("0x1000") input. */
export function parseNumericInput(raw: string): number | null {
  const text = raw.trim().replace(/[,_\s]/g, '');
  if (!text) return null;
  if (/^0x[0-9a-f]+$/i.test(text)) {
    const value = Number.parseInt(text.slice(2), 16);
    return Number.isFinite(value) ? value : null;
  }
  if (!/^[+]?(\d+\.?\d*|\.\d+)(e[+]?\d+)?$/i.test(text)) return null;
  const value = Number(text);
  return Number.isFinite(value) && value >= 0 ? value : null;
}

export function formatUnitValue(value: number): string {
  if (!Number.isFinite(value)) return '--';
  if (Number.isInteger(value)) return String(value);
  const fixed = value.toFixed(4).replace(/0+$/, '').replace(/\.$/, '');
  return fixed === '0' && value > 0 ? value.toExponential(3) : fixed;
}

/** Local mirror of POST /api/tools/byte-calc used for instant feedback. */
export function computeByteCalc(value: string, unit: ByteUnit): ByteCalcResponse | null {
  const numeric = parseNumericInput(value);
  const def = BYTE_UNITS.find((u) => u.id === unit);
  if (numeric === null || !def) return null;
  const bytes = Math.round(numeric * def.factor);
  if (!Number.isSafeInteger(bytes)) return null;
  return {
    bytes,
    aligned4k: alignUp(bytes, 4096),
    aligned1m: alignUp(bytes, MiB),
    hex: toHex(bytes),
    formatted: BYTE_UNITS.map((u) => ({ unit: u.label, value: formatUnitValue(bytes / u.factor) })),
  };
}
