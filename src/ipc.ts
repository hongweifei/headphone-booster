import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  AudioStatus,
  LevelPayload,
  OutputDevice,
  Settings,
  SettingsPatch,
  StoredSettings,
} from './types';

export function isDesktopRuntime(): boolean {
  return isTauri();
}

export function fetchEngineStatus(): Promise<AudioStatus> {
  return invoke<AudioStatus>('engine_status');
}

export function fetchOutputDevices(): Promise<OutputDevice[]> {
  return invoke<OutputDevice[]>('list_output_devices');
}

export function fetchSettings(): Promise<StoredSettings> {
  return invoke<StoredSettings>('get_settings');
}

export function fetchAutostart(): Promise<boolean> {
  return invoke<boolean>('get_autostart');
}

export function setAutostart(enabled: boolean): Promise<boolean> {
  return invoke<boolean>('set_autostart', { enabled });
}

export function startEngine(settings: Settings): Promise<AudioStatus> {
  return invoke<AudioStatus>('start_engine', { options: settings });
}

export function stopEngine(): Promise<AudioStatus> {
  return invoke<AudioStatus>('stop_engine');
}

export function updateSettings(patch: SettingsPatch): Promise<AudioStatus> {
  return invoke<AudioStatus>('update_settings', { patch });
}

export function onEngineLevel(handler: (payload: LevelPayload) => void): Promise<UnlistenFn> {
  return listen<LevelPayload>('engine-level', (event) => handler(event.payload));
}

export function onEngineState(handler: (status: AudioStatus) => void): Promise<UnlistenFn> {
  return listen<AudioStatus>('engine-state', (event) => handler(event.payload));
}

export function onAutostartChanged(handler: (enabled: boolean) => void): Promise<UnlistenFn> {
  return listen<boolean>('autostart-changed', (event) => handler(event.payload));
}