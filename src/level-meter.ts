import type { LevelPayload } from './types';

const FLOOR_DB = -60;
const SILENCE_THRESHOLD_DB = FLOOR_DB + 0.05;
const PEAK_HOLD_MS = 1200;
const DECAY_DB_PER_SECOND = 12;
const ATTACK_PER_SECOND = 26;
const READOUT_INTERVAL_MS = 80;
const ARIA_INTERVAL_MS = 500;
const PEAK_MARKER_MAX_PERCENT = 99.6;
const MINUS = '\u2212';

export interface MeterChannelElements {
  track: HTMLElement;
  fill: HTMLElement;
  peak: HTMLElement;
  value: HTMLElement;
}

interface ChannelState {
  current: number;
  heldPeak: number;
  holdUntil: number;
  target: number;
}

function createChannel(): ChannelState {
  return {
    current: FLOOR_DB,
    heldPeak: FLOOR_DB,
    holdUntil: 0,
    target: FLOOR_DB,
  };
}

function clampDb(value: number): number {
  if (!Number.isFinite(value)) return FLOOR_DB;
  return Math.min(0, Math.max(FLOOR_DB, value));
}

function toPercent(db: number): number {
  return ((db - FLOOR_DB) / -FLOOR_DB) * 100;
}

function formatLevel(db: number): string {
  if (!Number.isFinite(db) || db <= SILENCE_THRESHOLD_DB) return `${MINUS}∞`;
  if (Math.abs(db) < 0.005) return '0.00';
  return db < 0 ? `${MINUS}${Math.abs(db).toFixed(2)}` : db.toFixed(2);
}

export class LevelMeter {
  private readonly left: MeterChannelElements;
  private readonly right: MeterChannelElements;
  private readonly channels: [ChannelState, ChannelState] = [createChannel(), createChannel()];
  private active = false;
  private frame: number | null = null;
  private lastFrameAt = 0;
  private lastReadoutAt = 0;
  private lastAriaAt = 0;

  constructor(left: MeterChannelElements, right: MeterChannelElements) {
    this.left = left;
    this.right = right;
    this.render(true, performance.now());
  }

  setActive(active: boolean): void {
    if (this.active === active) return;
    this.active = active;

    if (active) {
      this.lastFrameAt = performance.now();
      this.frame = requestAnimationFrame(this.tick);
      return;
    }

    this.stop();
    this.channels[0] = createChannel();
    this.channels[1] = createChannel();
    this.render(true, performance.now());
  }

  update(payload: LevelPayload): void {
    if (!this.active) return;
    this.channels[0].target = clampDb(payload.peakL);
    this.channels[1].target = clampDb(payload.peakR);
  }

  private stop(): void {
    if (this.frame !== null) {
      cancelAnimationFrame(this.frame);
      this.frame = null;
    }
  }

  private readonly tick = (now: number): void => {
    if (!this.active) {
      this.frame = null;
      return;
    }

    const dt = Math.min(0.1, Math.max(0, (now - this.lastFrameAt) / 1000));
    this.lastFrameAt = now;

    this.advance(this.channels[0], dt, now);
    this.advance(this.channels[1], dt, now);
    this.render(false, now);

    this.frame = requestAnimationFrame(this.tick);
  };

  private advance(channel: ChannelState, dt: number, now: number): void {
    if (channel.target > channel.current) {
      const response = 1 - Math.exp(-ATTACK_PER_SECOND * dt);
      channel.current += (channel.target - channel.current) * response;
      if (channel.target - channel.current < 0.02) channel.current = channel.target;
    } else if (channel.target < channel.current) {
      channel.current = Math.max(channel.target, channel.current - DECAY_DB_PER_SECOND * dt);
    }

    if (channel.current >= channel.heldPeak) {
      channel.heldPeak = channel.current;
      channel.holdUntil = now + PEAK_HOLD_MS;
    } else if (now >= channel.holdUntil) {
      channel.heldPeak = Math.max(
        channel.current,
        channel.heldPeak - DECAY_DB_PER_SECOND * dt,
      );
    }
  }

  private render(force: boolean, now: number): void {
    const updateReadout = force || now - this.lastReadoutAt >= READOUT_INTERVAL_MS;
    const updateAria = force || now - this.lastAriaAt >= ARIA_INTERVAL_MS;

    if (updateReadout) this.lastReadoutAt = now;
    if (updateAria) this.lastAriaAt = now;

    this.renderChannel(this.left, this.channels[0], updateReadout, updateAria);
    this.renderChannel(this.right, this.channels[1], updateReadout, updateAria);
  }

  private renderChannel(
    elements: MeterChannelElements,
    channel: ChannelState,
    updateReadout: boolean,
    updateAria: boolean,
  ): void {
    elements.fill.style.width = `${toPercent(channel.current).toFixed(2)}%`;

    const peakPercent = Math.min(PEAK_MARKER_MAX_PERCENT, toPercent(channel.heldPeak));
    elements.peak.style.left = `${peakPercent.toFixed(2)}%`;
    elements.peak.style.opacity = channel.heldPeak > SILENCE_THRESHOLD_DB ? '1' : '0';

    if (updateReadout) {
      elements.value.textContent = `${formatLevel(channel.current)} dBFS`;
    }

    if (updateAria) {
      const silent = channel.current <= SILENCE_THRESHOLD_DB;
      elements.track.setAttribute(
        'aria-valuenow',
        silent ? String(FLOOR_DB) : channel.current.toFixed(2),
      );
      elements.track.setAttribute(
        'aria-valuetext',
        silent ? '静音' : `${formatLevel(channel.current)} dBFS`,
      );
    }
  }
}