import type { SettingsPatch } from './types';

const MIN_INTERVAL_MS = 50;

export interface SettingsSender {
  (patch: SettingsPatch): void;
  hasPending(): boolean;
}

export function createSettingsSender(
  send: (patch: SettingsPatch) => Promise<unknown>,
  onError: (error: unknown) => void,
): SettingsSender {
  let queued: SettingsPatch | null = null;
  let timer: number | null = null;
  let inFlight = false;
  let lastSentAt = 0;

  const schedule = (): void => {
    if (timer !== null) return;
    const wait = Math.max(0, lastSentAt + MIN_INTERVAL_MS - performance.now());
    timer = window.setTimeout(flush, wait);
  };

  const flush = (): void => {
    timer = null;
    if (inFlight || queued === null) return;

    const patch = queued;
    queued = null;
    inFlight = true;
    lastSentAt = performance.now();

    void send(patch)
      .catch(onError)
      .finally(() => {
        inFlight = false;
        if (queued !== null) schedule();
      });
  };

  const sender = ((patch: SettingsPatch) => {
    queued = queued === null ? { ...patch } : { ...queued, ...patch };
    schedule();
  }) as SettingsSender;

  sender.hasPending = () => queued !== null || timer !== null || inFlight;

  return sender;
}