import { inject, Injectable, signal } from '@angular/core';
import { HmuxApi } from './api.service';
import { countWords, dropWords, joinVoiceText, typingDelta, VoiceEvent } from './voice';
import { VoiceSounds, voiceSounds } from './voice-sounds';

/** What the service needs from the backend (HmuxApi in the app, a fake in tests). */
export interface VoiceApi {
  voiceStatus(): Promise<{ supported: boolean }>;
  voiceStart(lang?: string): Promise<void>;
  voiceStop(): Promise<void>;
  voiceCancel(): Promise<void>;
  onVoiceEvent(cb: (e: VoiceEvent) => void): Promise<() => void>;
  /** Types into a terminal pane (local or remote). */
  writePane(agentId: string, data: string): Promise<void>;
  /** A lost link came back. */
  onResync?(cb: () => void): Promise<unknown>;
}

/** Where a session's text goes: the Claude tab's message box, or typed into a terminal pane. */
export type VoiceTarget = 'composer' | 'pane';

export type VoicePhase = 'idle' | 'recording' | 'stopping';

/** Longest dictation before it stops on its own. */
const MAX_MS = 20 * 60_000;
/** How long to wait for the engine to end after stop or cancel before giving up on it. */
const END_GRACE_MS = 5_000;

/**
 * One dictation session at a time, owned by the tab it started in. A pane
 * session's text is typed into the pane as it is heard, without Enter; the
 * owner also gets it through `onFinal` once the engine has ended. Nothing
 * here ever sends a message.
 */
@Injectable({ providedIn: 'root', useFactory: () => new VoiceService(inject(HmuxApi), window, voiceSounds) })
export class VoiceService {
  readonly phase = signal<VoicePhase>('idle');
  readonly ownerId = signal<string | null>(null);
  readonly target = signal<VoiceTarget>('composer');
  readonly settled = signal('');
  readonly volatile = signal('');
  readonly level = signal(0);
  readonly elapsedMs = signal(0);
  readonly blocked = signal(false);
  readonly supported = signal(false);
  /** Resolves once support is known and events are subscribed. */
  readonly ready: Promise<void>;

  private finals: ((ownerId: string, text: string) => void)[] = [];
  private cancels: ((ownerId: string) => void)[] = [];
  private cancelled = false;
  /** Recording for as long as a key is down, rather than until the next click. */
  private held = true;
  /** All the engine has heard this session, and how many of its words `cut` has let go. */
  private heard = '';
  private cutWords = 0;
  /** What this session has typed into its pane. */
  private typed = '';
  private detached = false;
  private writes: Promise<void> = Promise.resolve();
  private startedAt = 0;
  private tick: ReturnType<typeof setInterval> | null = null;
  private maxTimer: ReturnType<typeof setTimeout> | null = null;
  private endTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(
    private readonly api: VoiceApi,
    win: EventTarget,
    private readonly sounds: VoiceSounds = { start() {}, stop() {} },
  ) {
    win.addEventListener('blur', () => this.release());
    // Writes sent as a link dropped may never have arrived.
    void Promise.resolve()
      .then(() => api.onResync?.(() => this.detach()))
      .catch(() => {});
    // A backend that can't answer (an older daemon, a failed call) means no dictation.
    this.ready = Promise.all([Promise.resolve().then(() => api.voiceStatus()), Promise.resolve().then(() => api.onVoiceEvent((e) => this.onEvent(e)))]).then(
      ([s]) => this.supported.set(s.supported),
      () => this.supported.set(false),
    );
  }

  onFinal(cb: (ownerId: string, text: string) => void): () => void {
    this.finals.push(cb);
    return () => (this.finals = this.finals.filter((f) => f !== cb));
  }

  onCancel(cb: (ownerId: string) => void): () => void {
    this.cancels.push(cb);
    return () => (this.cancels = this.cancels.filter((f) => f !== cb));
  }

  async start(ownerId: string, target: VoiceTarget = 'composer', held = true): Promise<void> {
    if (this.phase() !== 'idle' || !this.supported()) return;
    this.held = held;
    this.phase.set('recording');
    this.ownerId.set(ownerId);
    this.target.set(target);
    this.settled.set('');
    this.volatile.set('');
    this.level.set(0);
    this.elapsedMs.set(0);
    this.cancelled = false;
    this.heard = '';
    this.cutWords = 0;
    this.typed = '';
    this.detached = false;
    this.blocked.set(false);
    this.startedAt = Date.now();
    this.tick = setInterval(() => this.elapsedMs.set(Date.now() - this.startedAt), 100);
    this.maxTimer = setTimeout(() => this.stop(), MAX_MS);
    try {
      await this.api.voiceStart(navigator.language);
      if (this.phase() === 'recording') this.sounds.start();
    } catch {
      this.reset();
    }
  }

  /** The key was let go, or may have been: another app has the keyboard. A clicked session goes on. */
  release(): void {
    if (this.held) this.stop();
  }

  stop(): void {
    if (this.phase() !== 'recording') return;
    this.phase.set('stopping');
    this.sounds.stop();
    this.clearTimers();
    this.endTimer = setTimeout(() => this.end(), END_GRACE_MS);
    void this.api.voiceStop().catch(() => this.end());
  }

  cancel(): void {
    const owner = this.ownerId();
    if (this.phase() === 'idle' || owner === null) return;
    this.cancelled = true;
    this.phase.set('stopping');
    this.settled.set('');
    this.volatile.set('');
    this.clearTimers();
    this.endTimer = setTimeout(() => this.end(), END_GRACE_MS);
    this.type('');
    for (const cb of this.cancels) cb(owner);
    void this.api.voiceCancel().catch(() => this.end());
  }

  /**
   * The words so far were sent: keep listening, but report only what comes
   * after them. The engine repeats the whole session in every update and may
   * still revise its last words, so they are dropped by count, not by text.
   */
  cut(): void {
    if (this.phase() === 'idle') return;
    this.cutWords = countWords(this.heard);
    this.settled.set('');
    this.volatile.set('');
  }

  /** The user took over the pane: write nothing more this session. */
  detach(): void {
    this.detached = true;
  }

  /** Makes the owner pane read `next`, for a pane session. Writes stay in order. */
  private type(next: string): void {
    const owner = this.ownerId();
    if (this.target() !== 'pane' || owner === null || this.detached) return;
    // A newline or escape from the engine must never reach the terminal.
    const clean = next.replace(/[\x00-\x1f\x7f-\x9f]+/g, ' ').normalize('NFC');
    const data = typingDelta(this.typed, clean);
    if (data === null) return this.detach();
    if (!data) return;
    this.typed = clean;
    this.writes = this.writes
      .then(() => (this.detached ? undefined : this.api.writePane(owner, data)))
      // What is on screen is now unknown: erasing more could eat the user's text.
      .catch(() => this.detach());
  }

  private onEvent(e: VoiceEvent): void {
    if (this.phase() === 'idle') return;
    switch (e.t) {
      case 'text':
        if (this.cancelled) break;
        this.heard = joinVoiceText(e.settled, e.volatile);
        this.settled.set(dropWords(e.settled, this.cutWords));
        this.volatile.set(this.cutWords ? dropWords(e.volatile, this.cutWords - countWords(e.settled)) : e.volatile);
        // An empty update never erases: only Esc takes words back out.
        if (joinVoiceText(e.settled, e.volatile)) this.type(joinVoiceText(e.settled, e.volatile));
        break;
      case 'level':
        this.level.set(e.rms);
        break;
      case 'error':
        if (e.code === 'denied') this.blocked.set(true);
        break;
      case 'ended':
        this.end();
        break;
    }
  }

  private end(): void {
    const owner = this.ownerId();
    const text = joinVoiceText(this.settled(), this.volatile());
    if (owner !== null && !this.cancelled && text) {
      // A pane is typed into from here, not from its component: the tab may
      // have been switched away (and its pane destroyed) before the engine ended.
      this.type(text);
      for (const cb of this.finals) cb(owner, text);
    }
    this.reset();
  }

  private reset(): void {
    this.clearTimers();
    this.phase.set('idle');
    this.ownerId.set(null);
    this.level.set(0);
  }

  private clearTimers(): void {
    if (this.tick) clearInterval(this.tick);
    if (this.maxTimer) clearTimeout(this.maxTimer);
    if (this.endTimer) clearTimeout(this.endTimer);
    this.tick = this.maxTimer = this.endTimer = null;
  }
}
