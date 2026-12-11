import './styles.css';
import {
  fetchAutostart,
  fetchEngineStatus,
  fetchOutputDevices,
  fetchSettings,
  isDesktopRuntime,
  onAutostartChanged,
  onEngineLevel,
  onEngineState,
  setAutostart,
  startEngine,
  stopEngine,
  updateSettings,
} from './ipc';
import { LevelMeter } from './level-meter';
import {
  DEFAULT_GAIN,
  GAIN_MAX,
  GAIN_MIN,
  GAIN_STEP,
  loadSettings,
  normalizeSettings,
  parseGain,
  saveSettings,
} from './settings';
import { createSettingsSender } from './settings-sender';
import type { AudioStatus, LevelPayload, OutputDevice, StoredSettings } from './types';

const MINUS = '\u2212';

function byId<T extends HTMLElement>(id: string): T {
  const element = document.getElementById(id);
  if (element === null) throw new Error(`界面元素缺失：${id}`);
  return element as T;
}

function bySelector<T extends Element>(selector: string): T {
  const element = document.querySelector<T>(selector);
  if (element === null) throw new Error(`界面元素缺失：${selector}`);
  return element;
}

const elements = {
  statusPill: byId<HTMLDivElement>('status-pill'),
  statusText: byId<HTMLSpanElement>('status-text'),
  errorBanner: byId<HTMLDivElement>('error-banner'),
  errorMessage: byId<HTMLParagraphElement>('error-message'),
  dismissError: byId<HTMLButtonElement>('dismiss-error'),
  gainSlider: byId<HTMLInputElement>('gain-slider'),
  gainNumber: byId<HTMLSpanElement>('gain-number'),
  limiterSwitch: byId<HTMLButtonElement>('limiter-switch'),
  monoSwitch: byId<HTMLButtonElement>('mono-switch'),
  reduction: byId<HTMLSpanElement>('reduction-readout'),
  signalPath: byId<HTMLOListElement>('signal-path'),
  limiterStep: bySelector<HTMLElement>('[data-step="limiter"]'),
  deviceSelect: byId<HTMLSelectElement>('device-select'),
  refreshButton: byId<HTMLButtonElement>('refresh-devices'),
  autostartSwitch: byId<HTMLButtonElement>('autostart-switch'),
  engineButton: byId<HTMLButtonElement>('toggle-engine'),
  infoBackend: byId<HTMLSpanElement>('info-backend'),
  infoCapture: byId<HTMLSpanElement>('info-capture'),
  infoOutput: byId<HTMLSpanElement>('info-output'),
  infoFormat: byId<HTMLSpanElement>('info-format'),
};

const levelMeter = new LevelMeter(
  {
    track: byId<HTMLDivElement>('meter-l'),
    fill: byId<HTMLSpanElement>('meter-l-fill'),
    peak: byId<HTMLSpanElement>('meter-l-peak'),
    value: byId<HTMLSpanElement>('meter-l-value'),
  },
  {
    track: byId<HTMLDivElement>('meter-r'),
    fill: byId<HTMLSpanElement>('meter-r-fill'),
    peak: byId<HTMLSpanElement>('meter-r-peak'),
    value: byId<HTMLSpanElement>('meter-r-value'),
  },
);

const settings = loadSettings();
const preview = !isDesktopRuntime();

let status: AudioStatus | null = null;
let busy = false;
let initializing = !preview;
let deviceLoading = false;
let autostartLoading = !preview;
let autostartSaving = false;
let autostartEnabled = false;
let controlLockUntil = 0;
let lastReductionDb = 0;
let lastStatusError: string | null = null;
let dismissedStatusError: string | null = null;
let bannerSource: 'status' | 'command' | null = null;

const settingsSender = createSettingsSender(updateSettings, (error) => {
  showCommandError('更新设置失败', error);
});

function describeError(error: unknown): string {
  if (error instanceof Error && error.message.trim().length > 0) return error.message.trim();
  if (typeof error === 'string' && error.trim().length > 0) return error.trim();
  if (error !== null && typeof error === 'object') {
    try {
      const serialized = JSON.stringify(error);
      if (serialized !== undefined && serialized !== '{}') return serialized;
    } catch {
      // 无法序列化时回退到字符串描述
    }
  }
  if (error === null || error === undefined) return '未知错误';
  const text = String(error).trim();
  return text.length > 0 && text !== '[object Object]' ? text : '未知错误';
}

function showBanner(message: string, source: 'status' | 'command'): void {
  elements.errorMessage.textContent = message;
  elements.errorBanner.hidden = false;
  bannerSource = source;
}

function hideBanner(): void {
  elements.errorBanner.hidden = true;
  bannerSource = null;
}

function showCommandError(context: string, error: unknown): void {
  showBanner(`${context}：${describeError(error)}`, 'command');
}

function syncStatusError(error: string | null): void {
  const message = error?.trim() ?? '';

  if (message.length === 0) {
    lastStatusError = null;
    dismissedStatusError = null;
    if (bannerSource === 'status') hideBanner();
    return;
  }

  if (message !== lastStatusError) {
    lastStatusError = message;
    dismissedStatusError = null;
  }

  if (message !== dismissedStatusError && elements.errorBanner.hidden) {
    showBanner(message, 'status');
  }
}

function renderGain(): void {
  const gain = settings.gainDb;
  elements.gainNumber.textContent = `+${gain.toFixed(1)}`;
  elements.gainSlider.value = String(gain);
  elements.gainSlider.style.setProperty('--gain-fill', `${(gain / GAIN_MAX) * 100}%`);
  elements.gainSlider.setAttribute('aria-valuetext', `+${gain.toFixed(1)} dB`);
}

function renderSwitches(): void {
  elements.limiterSwitch.setAttribute('aria-checked', String(settings.limiterEnabled));
  elements.monoSwitch.setAttribute('aria-checked', String(settings.monoEnabled));
}

function renderStatusPill(): void {
  if (preview) {
    elements.statusPill.dataset.state = 'preview';
    elements.statusText.textContent = '请在桌面应用中使用';
    return;
  }

  const running = status?.running === true;
  elements.statusPill.dataset.state = running ? 'running' : 'idle';
  elements.statusText.textContent = running ? '运行中' : '已停止';
}

function formatAudioFormat(engine: AudioStatus): string {
  const { sampleRate, channels } = engine;
  if (!Number.isFinite(sampleRate) || sampleRate <= 0 || !Number.isFinite(channels) || channels <= 0) {
    return '—';
  }
  const kHz = sampleRate / 1000;
  return `${Number.isInteger(kHz) ? kHz : kHz.toFixed(1)} kHz · ${channels} 声道`;
}

function renderInfo(): void {
  const engine = status !== null && status.running ? status : null;
  elements.infoBackend.textContent = engine?.backend.trim() || '—';
  elements.infoCapture.textContent = engine?.captureLabel.trim() || '—';
  elements.infoOutput.textContent = engine?.outputLabel.trim() || '—';
  elements.infoFormat.textContent = engine ? formatAudioFormat(engine) : '—';
}

function renderPath(): void {
  const running = !preview && status?.running === true;
  elements.signalPath.dataset.active = String(running);
  elements.limiterStep.classList.toggle('is-dimmed', !settings.limiterEnabled);
}

function renderReduction(): void {
  const visible =
    !preview &&
    status?.running === true &&
    settings.limiterEnabled &&
    lastReductionDb > 0.05;

  elements.reduction.hidden = !visible;
  if (visible) {
    elements.reduction.textContent = `限幅 ${MINUS}${lastReductionDb.toFixed(1)} dB`;
  }
}

function renderAction(): void {
  const running = status?.running === true;
  elements.engineButton.textContent = busy ? '处理中…' : running ? '停止外放' : '开始外放';
  elements.engineButton.classList.toggle('button--stop', running && !busy);
  elements.engineButton.setAttribute('aria-busy', String(busy));
}

function renderAvailability(): void {
  const locked = preview || busy || initializing;
  elements.gainSlider.disabled = locked;
  elements.limiterSwitch.disabled = locked;
  elements.monoSwitch.disabled = locked;
  elements.deviceSelect.disabled = locked || deviceLoading;
  elements.refreshButton.disabled = locked || deviceLoading;
  elements.engineButton.disabled = locked;
}

function renderBackground(): void {
  elements.autostartSwitch.setAttribute('aria-checked', String(autostartEnabled));
  elements.autostartSwitch.setAttribute('aria-busy', String(autostartSaving));
  elements.autostartSwitch.disabled =
    preview || initializing || autostartLoading || autostartSaving;
}

function adoptEngineSettings(next: AudioStatus): void {
  if (busy || Date.now() <= controlLockUntil || settingsSender.hasPending()) return;

  let changed = false;

  const gain = parseGain(next.gainDb);
  if (gain !== null && gain !== settings.gainDb) {
    settings.gainDb = gain;
    changed = true;
  }

  if (typeof next.limiterEnabled === 'boolean' && next.limiterEnabled !== settings.limiterEnabled) {
    settings.limiterEnabled = next.limiterEnabled;
    changed = true;
  }

  if (typeof next.monoEnabled === 'boolean' && next.monoEnabled !== settings.monoEnabled) {
    settings.monoEnabled = next.monoEnabled;
    changed = true;
  }

  if (!changed) return;

  saveSettings(settings);
  renderGain();
  renderSwitches();
  renderPath();
  renderReduction();
}

function applyStatus(next: AudioStatus, adoptSettings = true): void {
  status = next;

  if (!preview && adoptSettings && !initializing) adoptEngineSettings(next);
  if (!next.running) lastReductionDb = 0;

  levelMeter.setActive(!preview && next.running);
  renderStatusPill();
  renderInfo();
  renderPath();
  renderReduction();
  renderAction();
  renderAvailability();
  syncStatusError(typeof next.error === 'string' ? next.error : null);
}

function handleLevel(payload: LevelPayload): void {
  if (preview) return;
  lastReductionDb = Number.isFinite(payload.reductionDb) ? Math.max(0, payload.reductionDb) : 0;
  levelMeter.update(payload);
  renderReduction();
}

async function subscribeEvents(): Promise<void> {
  try {
    await onEngineLevel(handleLevel);
  } catch (error) {
    showCommandError('订阅电平事件失败', error);
  }

  try {
    await onEngineState((next) => applyStatus(next));
  } catch (error) {
    showCommandError('订阅引擎状态失败', error);
  }

  try {
    await onAutostartChanged((enabled) => {
      autostartEnabled = enabled;
      renderBackground();
    });
  } catch (error) {
    showCommandError('订阅开机自启事件失败', error);
  }
}

async function loadStatus(): Promise<void> {
  try {
    const current = await fetchEngineStatus();
    applyStatus(current, current.running);
  } catch (error) {
    showCommandError('读取引擎状态失败', error);
  }
}

function populateDevices(devices: OutputDevice[]): void {
  const fragment = document.createDocumentFragment();
  const followSystem = document.createElement('option');
  followSystem.value = '';
  followSystem.textContent = '跟随系统默认输出';
  fragment.append(followSystem);

  for (const device of devices) {
    const option = document.createElement('option');
    option.value = device.id;
    option.textContent = device.name;
    fragment.append(option);
  }

  elements.deviceSelect.replaceChildren(fragment);

  const savedDevice = settings.outputDeviceId;
  if (savedDevice !== null && !devices.some((device) => device.id === savedDevice)) {
    settings.outputDeviceId = null;
    saveSettings(settings);
    settingsSender({ outputDeviceId: null });
  }

  elements.deviceSelect.value = settings.outputDeviceId ?? '';
}

async function loadDevices(): Promise<void> {
  if (preview || deviceLoading) return;

  deviceLoading = true;
  renderAvailability();

  try {
    populateDevices(await fetchOutputDevices());
  } catch (error) {
    showCommandError('读取输出设备失败', error);
  } finally {
    deviceLoading = false;
    renderAvailability();
  }
}

async function syncSettings(): Promise<void> {
  let saved: StoredSettings;

  try {
    saved = await fetchSettings();
  } catch (error) {
    showCommandError('读取保存的设置失败', error);
    return;
  }

  if (saved === null) {
    try {
      await updateSettings({ ...settings });
    } catch (error) {
      showCommandError('保存初始设置失败', error);
    }
    return;
  }

  Object.assign(settings, normalizeSettings(saved));
  saveSettings(settings);
  renderGain();
  renderSwitches();
  renderPath();
  renderReduction();
}

async function loadAutostart(): Promise<void> {
  try {
    autostartEnabled = await fetchAutostart();
  } catch (error) {
    showCommandError('读取开机自启状态失败', error);
  } finally {
    autostartLoading = false;
    renderBackground();
  }
}

async function bootstrap(): Promise<void> {
  await subscribeEvents();
  await syncSettings();
  await loadAutostart();
  await Promise.all([loadStatus(), loadDevices()]);
}

function markControlInteraction(): void {
  controlLockUntil = Date.now() + 600;
}

function handleGainInput(): void {
  if (preview || busy || initializing) return;

  const gain = parseGain(Number(elements.gainSlider.value)) ?? DEFAULT_GAIN;
  settings.gainDb = gain;
  markControlInteraction();
  saveSettings(settings);
  renderGain();
  settingsSender({ gainDb: gain });
}

function toggleLimiter(): void {
  if (preview || busy || initializing) return;

  settings.limiterEnabled = !settings.limiterEnabled;
  markControlInteraction();
  saveSettings(settings);
  renderSwitches();
  renderPath();
  renderReduction();
  settingsSender({ limiterEnabled: settings.limiterEnabled });
}

function toggleMono(): void {
  if (preview || busy || initializing) return;

  settings.monoEnabled = !settings.monoEnabled;
  markControlInteraction();
  saveSettings(settings);
  renderSwitches();
  settingsSender({ monoEnabled: settings.monoEnabled });
}

function handleDeviceChange(): void {
  if (preview || busy || initializing || deviceLoading) return;

  settings.outputDeviceId = elements.deviceSelect.value === '' ? null : elements.deviceSelect.value;
  markControlInteraction();
  saveSettings(settings);
  settingsSender({ outputDeviceId: settings.outputDeviceId });
}

async function handleAutostartToggle(): Promise<void> {
  if (preview || initializing || autostartLoading || autostartSaving) return;

  autostartSaving = true;
  renderBackground();

  try {
    autostartEnabled = await setAutostart(!autostartEnabled);
  } catch (error) {
    showCommandError('切换开机自启失败', error);
  } finally {
    autostartSaving = false;
    renderBackground();
  }
}

async function handleEngineToggle(): Promise<void> {
  if (preview || busy || initializing) return;

  const stopping = status?.running === true;
  busy = true;
  renderAction();
  renderAvailability();

  let next: AudioStatus | null = null;

  try {
    next = stopping ? await stopEngine() : await startEngine({ ...settings });
  } catch (error) {
    showCommandError(stopping ? '停止外放失败' : '开始外放失败', error);
  } finally {
    busy = false;
    renderAction();
    renderAvailability();
  }

  if (next !== null) applyStatus(next);
}

function bindEvents(): void {
  elements.gainSlider.addEventListener('input', handleGainInput);
  elements.limiterSwitch.addEventListener('click', toggleLimiter);
  elements.monoSwitch.addEventListener('click', toggleMono);
  elements.deviceSelect.addEventListener('change', handleDeviceChange);
  elements.autostartSwitch.addEventListener('click', () => {
    void handleAutostartToggle();
  });

  elements.refreshButton.addEventListener('click', () => {
    void loadDevices();
  });

  elements.engineButton.addEventListener('click', () => {
    void handleEngineToggle();
  });

  elements.dismissError.addEventListener('click', () => {
    if (bannerSource === 'status' && lastStatusError !== null) {
      dismissedStatusError = lastStatusError;
    }
    hideBanner();
  });
}

function initialize(): void {
  elements.gainSlider.min = String(GAIN_MIN);
  elements.gainSlider.max = String(GAIN_MAX);
  elements.gainSlider.step = String(GAIN_STEP);

  renderGain();
  renderSwitches();
  renderStatusPill();
  renderInfo();
  renderPath();
  renderReduction();
  renderAction();
  renderAvailability();
  renderBackground();
  bindEvents();

  if (preview) return;

  void bootstrap()
    .catch((error) => {
      showCommandError('初始化失败', error);
    })
    .finally(() => {
      initializing = false;
      renderAvailability();
      renderBackground();
    });
}

initialize();