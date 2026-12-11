export interface Settings {
  gainDb: number;
  limiterEnabled: boolean;
  monoEnabled: boolean;
  outputDeviceId: string | null;
}

export interface SettingsPatch {
  gainDb?: number;
  limiterEnabled?: boolean;
  monoEnabled?: boolean;
  outputDeviceId?: string | null;
}

/** `get_settings` 的返回值：首次运行尚未保存时为 null。 */
export type StoredSettings = Settings | null;

export interface AudioStatus {
  running: boolean;
  backend: string;
  captureLabel: string;
  outputLabel: string;
  sampleRate: number;
  channels: number;
  gainDb: number;
  limiterEnabled: boolean;
  monoEnabled: boolean;
  error: string | null;
}

export interface OutputDevice {
  /** 设备 id 即设备名 */
  id: string;
  name: string;
}

export interface LevelPayload {
  /** 峰值，单位 dBFS */
  peakL: number;
  /** 峰值，单位 dBFS */
  peakR: number;
  reductionDb: number;
  underruns: number;
}