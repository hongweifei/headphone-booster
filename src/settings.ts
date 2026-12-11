import type { Settings } from './types';

export const SETTINGS_STORAGE_KEY = 'headphone-booster.settings';
export const GAIN_MIN = 0;
export const GAIN_MAX = 30;
export const GAIN_STEP = 0.5;
export const DEFAULT_GAIN = 12;

const DEFAULT_SETTINGS: Settings = {
  gainDb: DEFAULT_GAIN,
  limiterEnabled: true,
  monoEnabled: false,
  outputDeviceId: null,
};

export function parseGain(value: unknown): number | null {
  if (typeof value !== 'number' || !Number.isFinite(value)) return null;
  if (value < GAIN_MIN || value > GAIN_MAX) return null;
  return Math.round(value / GAIN_STEP) * GAIN_STEP;
}

export function normalizeSettings(value: unknown): Settings {
  if (value === null || typeof value !== 'object') {
    return { ...DEFAULT_SETTINGS };
  }

  const record = value as Record<string, unknown>;
  const gainDb = parseGain(record.gainDb) ?? DEFAULT_GAIN;
  const limiterEnabled =
    typeof record.limiterEnabled === 'boolean' ? record.limiterEnabled : DEFAULT_SETTINGS.limiterEnabled;
  const monoEnabled =
    typeof record.monoEnabled === 'boolean' ? record.monoEnabled : DEFAULT_SETTINGS.monoEnabled;
  const outputDeviceId =
    typeof record.outputDeviceId === 'string' && record.outputDeviceId.length > 0
      ? record.outputDeviceId
      : null;

  return { gainDb, limiterEnabled, monoEnabled, outputDeviceId };
}

export function loadSettings(): Settings {
  try {
    const stored = window.localStorage.getItem(SETTINGS_STORAGE_KEY);
    if (stored === null) return { ...DEFAULT_SETTINGS };
    return normalizeSettings(JSON.parse(stored));
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

export function saveSettings(settings: Settings): void {
  try {
    window.localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // 存储不可用时保留本次会话内的设置
  }
}