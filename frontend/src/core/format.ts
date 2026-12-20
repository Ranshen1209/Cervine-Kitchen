/* Pure formatting helpers (no DOM). Covered by tests/compliance.test.ts. */

export const KiB = 1024;
export const MiB = 1024 * 1024;
export const GiB = 1024 * 1024 * 1024;

const BIN_UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'] as const;
const DEC_UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'] as const;

export interface FormatBytesOptions {
  /** Use 1024-based units (KiB, MiB). Defaults to true. */
  binary?: boolean;
  /** Fixed fraction digits. Defaults to 2 below 100 and 1 above. */
  digits?: number;
}

export function formatBytes(bytes: number | null | undefined, opts: FormatBytesOptions = {}): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return '--';
  const binary = opts.binary ?? true;
  const base = binary ? 1024 : 1000;
  const units = binary ? BIN_UNITS : DEC_UNITS;
  const sign = bytes < 0 ? '-' : '';
  let value = Math.abs(bytes);
  if (value < base) return `${sign}${Math.round(value)} B`;
  let index = 0;
  while (value >= base && index < units.length - 1) {
    value /= base;
    index += 1;
  }
  let digits = opts.digits ?? (value >= 100 ? 1 : 2);
  if (Number(value.toFixed(digits)) >= base && index < units.length - 1) {
    value /= base;
    index += 1;
    digits = opts.digits ?? 2;
  }
  return `${sign}${value.toFixed(digits)} ${units[index]}`;
}

const numberFormatter = new Intl.NumberFormat('zh-CN');

export function formatCount(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '--';
  return numberFormatter.format(value);
}

export function formatDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms) || ms < 0) return '--';
  if (ms < 1000) return `${Math.round(ms)} 毫秒`;
  const totalSeconds = ms / 1000;
  if (totalSeconds < 60) return `${totalSeconds.toFixed(1)} 秒`;
  const whole = Math.round(totalSeconds);
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor((whole % 3600) / 60);
  const seconds = whole % 60;
  if (hours > 0) return `${hours} 时 ${String(minutes).padStart(2, '0')} 分`;
  return `${minutes} 分 ${String(seconds).padStart(2, '0')} 秒`;
}

function pad2(n: number): string {
  return String(n).padStart(2, '0');
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return '--';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return '--';
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())} ${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
}

export function formatClock(iso: string | null | undefined): string {
  if (!iso) return '--:--:--';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return '--:--:--';
  return `${pad2(date.getHours())}:${pad2(date.getMinutes())}:${pad2(date.getSeconds())}`;
}

export function clampPercent(value: number | null | undefined): number | null {
  if (value === null || value === undefined || !Number.isFinite(value)) return null;
  return Math.min(100, Math.max(0, value));
}

export function formatPercent(value: number | null | undefined): string {
  const p = clampPercent(value);
  return p === null ? '--' : `${Math.round(p)}%`;
}

export function alignUp(value: number, align: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0;
  if (!Number.isFinite(align) || align <= 1) return Math.ceil(value);
  return Math.ceil(value / align) * align;
}

export function toHex(value: number): string {
  if (!Number.isFinite(value) || value < 0) return '0x0';
  return `0x${Math.round(value).toString(16).toUpperCase()}`;
}

export function baseName(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, '');
  const idx = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'));
  return idx >= 0 ? trimmed.slice(idx + 1) : trimmed;
}

export function fileExtension(name: string): string {
  const base = baseName(name).toLowerCase();
  const idx = base.lastIndexOf('.');
  return idx > 0 ? base.slice(idx + 1) : '';
}

export function orDash(value: string | null | undefined): string {
  return value && value.trim() ? value.trim() : '--';
}
