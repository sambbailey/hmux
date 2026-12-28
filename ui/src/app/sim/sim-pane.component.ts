import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, afterNextRender, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { HmuxApi, SimTabDto, SimTouchDto } from '../api.service';
import { ClaudeMarkComponent } from '../claude-mark.component';
import { PaneClipboard, isPasteKey } from '../clipboard';
import { clearPaneFocus } from '../pane-focus';
import { quietTextInput } from '../quiet-input';
import { SimHandle } from '../transport';
import { SimAction, SimMoreComponent } from './sim-more.component';
import { SimPickerComponent } from './sim-picker.component';
import { SimStore } from './sim-store';
import { SimTouch, unturned } from './sim-touch';
import { SimVideo } from './sim-video';
import { SimInfo, SimMsg, keyEvent } from './sim-wire';

const NARROW = 360;
const MAX_HEIGHT = 1400;
const RESIZE_MS = 250;
const NO_PICTURE_MS = 10_000;
const SAVED_MS = 3000;
/** How long an agent's tap shows. */
const TAP_MS = 600;

type Picture = 'opening' | 'live' | 'reconnecting' | { code: string; message: string };

/** What stands in the picture's place. */
interface Empty {
  title: string;
  text?: string;
  reason?: string;
  button?: { label: string; does: 'start' | 'retry' | 'choose' };
}

/** A simulator beside the terminals and chats: its screen, and the mouse and keyboard for it. Mock: `docs/design/simulator-pane-mock.html`, A. */
@Component({
  selector: 'hmx-sim-pane',
  imports: [SimPickerComponent, SimMoreComponent, ClaudeMarkComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    '(pointerdown)': 'focusCell.emit()',
    '(focusin)': 'focusCell.emit()',
    '(document:visibilitychange)': 'seen.set(!hidden())',
    '(window:blur)': 'letGo()',
  },
  template: `
    <div class="status-line" [class.tight]="tight()">
      <hmx-sim-picker #picker [tab]="tab()" (failed)="say($event, true)" />
      @if (said(); as m) {
        @if (!tight()) {
          <span class="said" [class.bad]="m.bad" role="status" [title]="m.text">{{ m.text }}</span>
        }
      } @else if (!narrow()) {
        @if (user(); as u) {
          @if (u.by === 'agent') {
            <span class="who" role="status" [title]="u.name + ' is using it'"><hmx-claude-mark [size]="12" /><span>{{ u.name }} is using it</span></span>
          }
        } @else if (device()) {
          <span class="mono os">{{ device()?.os }}</span>
        }
      }
      <span class="sp"></span>
      @if (user(); as u) {
        <button type="button" class="hold" [title]="u.by === 'agent' ? u.name + ' is using it' : 'Hand back to ' + u.name" (click)="swapHolder(u.by)">{{ u.by === 'agent' ? 'Take over' : 'Hand back' }}</button>
      } @else if (!narrow()) {
        <button type="button" class="ib" title="Home" aria-label="Home" [disabled]="!live()" (click)="act('home')">
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 7.5L8 2.8l5.5 4.7M4 6.5v6.7h8V6.5" /></svg>
        </button>
        <button type="button" class="ib" title="Screenshot (saved to Desktop)" aria-label="Screenshot" [disabled]="!running()" (click)="act('screenshot')">
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 5.2h2.6l1.2-1.7h4.4l1.2 1.7H14v7.6H2zM8 11a2.2 2.2 0 1 0 0-4.4A2.2 2.2 0 0 0 8 11" /></svg>
        </button>
        <button type="button" class="ib" title="Rotate" aria-label="Rotate" [disabled]="!live()" (click)="act('rotate')">
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 8.5h7.5v5.5H2zM5 5.5V2h5.5v3.5M13.5 6v3.5M12 8.2l1.5 1.5L15 8.2" /></svg>
        </button>
      }
      <hmx-sim-more [tools]="narrow() || !!user()" [live]="live()" [running]="running()" (pick)="act($event)" />
    </div>
    @if (note(); as n) {
      <div class="note" role="status">
        <span>{{ n.text }}</span>
        @if (n.repair) {
          <button type="button" class="hmx-gbtn" [disabled]="repairing()" (click)="repair()">{{ repairing() ? 'Repairing…' : 'Repair' }}</button>
        }
      </div>
    }
    <div class="stage" (pointerdown)="takeKeyboard($event)" (mousedown)="keepKeyboard($event)">
      <!-- A text field, so that dead keys, input methods and the emoji picker have somewhere to type. -->
      <textarea #keys class="keys" data-app-shortcuts [attr.aria-label]="tab().name + ' screen'" (keydown)="key($event)" (keyup)="key($event)" (input)="typed($event)" (compositionend)="typed()" (blur)="letGo()"></textarea>
      <div #room class="room" [style.--r]="ratio()" [class.tablet]="tablet()">
        <div class="phone" [class.off]="!live()">
          <div class="glass" (pointerdown)="down($event)" (pointermove)="move($event)" (pointerup)="up($event)" (pointercancel)="letGo()" (wheel)="wheel($event)">
            <canvas #screen [class.side]="turned()" [style.--turn]="orientation() + 'deg'" aria-hidden="true"></canvas>
            <!-- Tracked by the touch itself, so that each one fades from the start. -->
            @for (t of taps(); track t) {
              <span class="tap" aria-hidden="true" [style.left]="percent(t.from.x)" [style.top]="percent(t.from.y)" [style.--to-x]="percent((t.to ?? t.from).x)" [style.--to-y]="percent((t.to ?? t.from).y)"></span>
            }
          </div>
        </div>
      </div>
      <!-- In here, so that it lies under the note and its button. -->
      @if (tight() && said(); as m) {
        <div class="said under" [class.bad]="m.bad" role="status">{{ m.text }}</div>
      }
      @if (empty(); as e) {
        <div class="empty" role="status">
          <strong>{{ e.title }}</strong>
          @if (e.text) {
            <span>{{ e.text }}</span>
          }
          @if (e.reason) {
            <span class="reason">{{ e.reason }}</span>
          }
          @if (e.button; as b) {
            <button type="button" class="hmx-gbtn primary" (click)="$event.stopPropagation(); fix(b.does)">{{ b.label }}</button>
          }
        </div>
      }
    </div>
  `,
  styles: `
    :host { position: relative; flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; }
    .status-line {
      flex: none; display: flex; align-items: center; gap: 4px; box-sizing: border-box; min-height: 34px; padding: 0 18px 0 24px;
      font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); white-space: nowrap; user-select: none; -webkit-user-select: none;
    }
    .os { margin-left: 6px; font-size: calc(11.5px * var(--text-scale, 1)); }
    .said { min-width: 0; margin-left: 6px; overflow: hidden; text-overflow: ellipsis; }
    .said.bad { color: var(--danger); }
    .said.under {
      position: absolute; z-index: 1; top: 0; left: 0; right: 0; margin: 0; padding: 0 4px 4px 10px; pointer-events: none;
      background: var(--pane-bg); color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); overflow-wrap: anywhere;
    }
    .said.under.bad { color: var(--danger); }
    /* So that the device's name stays whole beside the button in a pane 200px wide. */
    .status-line.tight { gap: 2px; padding: 0 4px 0 10px; }
    .tight .sp { display: none; }
    .tight .hold { margin-left: auto; padding: 0 2px; }
    .who { display: flex; align-items: center; gap: 6px; min-width: 0; margin-left: 8px; color: var(--text-2); }
    .who span { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .sp { flex: 1; }
    .hold { flex: none; height: 26px; padding: 0 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text); font: inherit; }
    .hold:hover { background: var(--hover); }
    .hold:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    .ib { flex: none; display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
    .ib:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .ib:disabled { opacity: 0.4; }
    .ib:focus-visible { outline: 2px solid var(--accent); outline-offset: -1px; }
    .ib svg { width: 14px; height: 14px; fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; }
    .note { flex: none; display: flex; align-items: center; gap: 12px; margin: 2px 24px 6px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .note span { flex: 1; text-wrap: pretty; }
    .stage { position: relative; flex: 1; min-height: 0; padding: 4px 16px 16px; display: flex; }
    .keys { position: absolute; left: 50%; top: 50%; width: 1px; height: 1em; padding: 0; border: 0; opacity: 0; resize: none; pointer-events: none; }
    .room { flex: 1; min-width: 0; min-height: 0; display: grid; place-items: center; container-type: size; overflow: hidden; }
    /* The device itself, black in every theme. Its corners are a share of its short side. */
    .phone {
      --p: 1.4cqmin; --c: 0.155;
      /* The picture's height, with room for the bezel and its hairline. Not aspect-ratio: WebKit adds the padding to it. */
      --h: min(100cqh - 2 * var(--p) - 2px, (100cqw - 2 * var(--p) - 2px) / var(--r));
      --short: calc(var(--h) * min(1, var(--r)) + 2 * var(--p)); padding: var(--p);
      border-radius: calc(var(--short) * var(--c)); background: black; box-shadow: 0 0 0 1px var(--field-border);
    }
    .tablet .phone { --c: 0.05; }
    .phone.off { visibility: hidden; }
    .keys:focus ~ .room .phone { box-shadow: 0 0 0 1px var(--text-3); }
    .glass { position: relative; width: calc(var(--h) * var(--r)); height: var(--h); container-type: size; overflow: hidden; border-radius: calc(var(--short) * var(--c) - var(--p)); touch-action: none; }
    canvas { position: absolute; left: 50%; top: 50%; width: 100cqw; height: 100cqh; transform: translate(-50%, -50%) rotate(var(--turn)); }
    canvas.side { width: 100cqh; height: 100cqw; }
    /* Where an agent touched. The device looks the same in every theme, so this does too. */
    .tap {
      position: absolute; width: 26px; height: 26px; border-radius: 50%; translate: -50% -50%; pointer-events: none;
      background: color-mix(in srgb, black 28%, transparent); box-shadow: 0 0 0 1px color-mix(in srgb, white 70%, transparent);
      animation: tap 600ms ease-in forwards;
    }
    @keyframes tap { to { left: var(--to-x); top: var(--to-y); opacity: 0; } }
    @media (prefers-reduced-motion: reduce) { .tap { animation: none; } }
    .empty {
      position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 10px; padding: 0 28px;
      text-align: center; text-wrap: pretty; color: var(--text-2); font-size: calc(12.5px * var(--text-scale, 1));
    }
    .empty strong { color: var(--text); font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; }
    .reason { max-width: 360px; color: var(--text-3); overflow-wrap: anywhere; }
  `,
})
export class SimPaneComponent {
  private readonly api = inject(HmuxApi);
  private readonly sims = inject(SimStore);
  private readonly clipboard = inject(PaneClipboard);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  readonly tab = input.required<SimTabDto>();
  /** The cell that has focus. */
  readonly focused = input(false);
  /** Another screen lies over the panes. */
  readonly covered = input(false);
  readonly focusCell = output<void>();

  private readonly keys = viewChild.required<ElementRef<HTMLTextAreaElement>>('keys');
  private readonly room = viewChild.required<ElementRef<HTMLElement>>('room');
  private readonly screen = viewChild.required<ElementRef<HTMLCanvasElement>>('screen');
  private readonly picker = viewChild.required(SimPickerComponent);

  private readonly udid = computed(() => this.tab().udid);
  protected readonly device = computed(() => this.sims.device(this.udid()));
  protected readonly running = computed(() => this.device()?.state === 'on');
  /** The agent using it, or the one the owner took it from. */
  protected readonly user = computed(() => this.device()?.user ?? null);
  /** Narrow and held: the button takes the room that messages would have. */
  protected readonly tight = computed(() => this.narrow() && !!this.user());
  /** An agent's latest touch, while it shows. */
  protected readonly taps = signal<SimTouchDto[]>([]);
  private tapTimer: ReturnType<typeof setTimeout> | undefined;
  private readonly decodes = typeof VideoDecoder !== 'undefined';
  protected readonly seen = signal(!document.hidden);
  private readonly picture = signal<Picture>('opening');
  private readonly info = signal<SimInfo | null>(null);
  /** It showed a picture here: off now means shut down. */
  private readonly wasLive = signal(false);
  /** Bumped to open the stream again. */
  private readonly attempt = signal(0);
  protected readonly live = computed(() => this.picture() === 'live' && this.streams());
  private readonly streams = computed(() => this.running() && this.decodes && this.seen() && !this.covered());
  private readonly size = signal({ w: 0, h: 0 });
  private readonly width = signal(0);
  protected readonly narrow = computed(() => this.width() > 0 && this.width() < NARROW);
  protected readonly said = signal<{ text: string; bad: boolean } | null>(null);
  private saidTimer: ReturnType<typeof setTimeout> | undefined;
  protected readonly repairing = signal(false);

  protected readonly orientation = computed(() => this.info()?.orientation ?? 0);
  protected readonly turned = computed(() => this.orientation() % 180 !== 0);
  /** The upright screen's width over its height. */
  private readonly upright = computed(() => {
    const i = this.info();
    return i ? i.width / i.height : 402 / 874;
  });
  protected readonly ratio = computed(() => (this.turned() ? 1 / this.upright() : this.upright()));
  /** Screens this wide have nearly square corners: iPads, and phones with a Home button. */
  protected readonly tablet = computed(() => this.upright() > 0.5);

  private handle: SimHandle | null = null;
  private video: SimVideo | null = null;
  private asked = 0;
  /** Keys pressed here and not yet released, by the physical key: modifiers change `e.key`. */
  private readonly pressed = new Map<string, number>();
  private waiting: ReturnType<typeof setTimeout> | undefined;
  private readonly finger = new SimTouch(
    (phase, p) => this.handle?.input({ t: 'touch', phase, ...unturned(p, untracked(this.orientation)) }),
    (e) => this.handle?.input(e),
  );

  protected readonly empty = computed<Empty | null>(() => {
    const name = this.tab().name;
    const d = this.device();
    const start = { does: 'start' as const, label: 'Start' };
    const shutDown: Empty = { title: `${name} was shut down`, button: start };
    if (!d) return { title: `${name} is not installed any more`, button: { label: 'Choose another', does: 'choose' } };
    if (!this.decodes) return { title: 'Showing simulators needs macOS 13.3 or later' };
    if (d.state === 'starting') return { title: `Starting ${name}…` };
    if (d.state !== 'on') {
      if (d.bootError) return { title: `Couldn't start ${name}`, reason: d.bootError, button: { ...start, label: 'Try again' } };
      return this.wasLive() ? shutDown : { title: 'No simulator running', button: { ...start, label: `Start ${name}` } };
    }
    const p = this.picture();
    if (p === 'reconnecting') return { title: 'Reconnecting…' };
    if (typeof p === 'string') return null;
    if (p.code === 'shutdown') return shutDown;
    return { title: "Can't show the simulator", text: 'This Xcode version may not be supported yet.', reason: p.message, button: { label: 'Try again', does: 'retry' } };
  });
  protected readonly note = computed(() => {
    if (!this.live()) return null;
    if (this.info()?.input === false) return { text: "Taps don't work with this Xcode", repair: false };
    return this.device()?.touch === 'dead' ? { text: "Taps don't work on this simulator. Repairing closes its open apps.", repair: true } : null;
  });

  constructor() {
    // No agent is being looked at: one that finishes now still says so.
    effect(() => {
      if (!this.focused()) return;
      clearPaneFocus(this.api);
      untracked(() => this.focus());
    });
    effect(() => {
      this.udid();
      untracked(() => {
        this.wasLive.set(false);
        this.info.set(null);
        this.taps.set([]);
      });
    });
    const touches = this.api.onSimulatorTouch((t) => {
      if (t.udid !== this.udid()) return;
      this.taps.set([t]);
      clearTimeout(this.tapTimer);
      this.tapTimer = setTimeout(() => this.taps.set([]), TAP_MS);
    });
    // Nobody holds it any more: the button goes, and the keyboard would go with it.
    effect(() => {
      if (this.user()) return;
      untracked(() => {
        const at = document.activeElement;
        if (at?.matches('.hold') && this.host.contains(at)) this.keys().nativeElement.focus({ preventScroll: true });
      });
    });
    const measured = signal(false);
    effect(() => {
      const udid = this.udid();
      this.attempt();
      const on = this.streams() && measured();
      untracked(() => {
        this.stop();
        if (on) this.start(udid);
      });
    });
    // As large as it is drawn, once the size has settled.
    let settle: ReturnType<typeof setTimeout> | undefined;
    effect(() => {
      this.size();
      this.ratio();
      clearTimeout(settle);
      settle = setTimeout(() => {
        const h = this.wanted();
        if (!this.handle || h === this.asked) return;
        this.asked = h;
        this.handle.size(h);
      }, RESIZE_MS);
    });
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(() => this.measure());
    afterNextRender(() => {
      quietTextInput(this.keys().nativeElement);
      this.measure();
      measured.set(true);
      observer?.observe(this.host);
      observer?.observe(this.room().nativeElement);
    });
    inject(DestroyRef).onDestroy(() => {
      observer?.disconnect();
      clearTimeout(settle);
      clearTimeout(this.saidTimer);
      clearTimeout(this.tapTimer);
      void touches.then((off) => off());
      this.stop();
    });
  }

  /** Give the picture the keyboard, unless something in this pane has it. */
  focus(): void {
    if (!this.host.contains(document.activeElement)) this.keys().nativeElement.focus({ preventScroll: true });
  }

  protected hidden(): boolean {
    return document.hidden;
  }

  private measure(): void {
    const { clientWidth: w, clientHeight: h } = this.room().nativeElement;
    this.width.set(this.host.clientWidth);
    this.size.update((s) => (s.w === w && s.h === h ? s : { w, h }));
  }

  /** The upright picture's height in the screen's own pixels. */
  private wanted(): number {
    const { w, h } = untracked(this.size);
    if (!w || !h) return MAX_HEIGHT;
    const upright = untracked(this.upright);
    const long = untracked(this.turned) ? Math.min(w, h / upright) : Math.min(h, w / upright);
    return Math.min(MAX_HEIGHT, Math.round(long * (window.devicePixelRatio || 1)));
  }

  private start(udid: string): void {
    this.picture.set('opening');
    const video = (this.video = new SimVideo(this.screen().nativeElement, {
      drawn: () => {
        if (untracked(this.picture) === 'live') return;
        clearTimeout(this.waiting);
        this.picture.set('live');
        this.wasLive.set(true);
      },
      needFull: () => this.handle?.input({ t: 'keyframe' }),
      failed: (message) => this.fail('video', message),
    }));
    this.expectPicture();
    this.asked = this.wanted();
    this.handle = this.api.openSim(udid, this.asked, (m) => {
      if (this.video === video) this.take(m, video);
    });
  }

  private take(m: SimMsg, video: SimVideo): void {
    if (m.kind === 'error') {
      if (m.code !== 'reconnecting') return this.fail(m.code, m.message);
      clearTimeout(this.waiting);
      this.picture.set('reconnecting');
      return;
    }
    if (m.kind === 'info') {
      this.info.set(m);
      if (untracked(this.picture) !== 'live') this.expectPicture();
    }
    video.push(m);
  }

  private expectPicture(): void {
    clearTimeout(this.waiting);
    this.waiting = setTimeout(() => {
      this.handle?.input({ t: 'restart' });
      this.fail('no_picture', 'No picture came for 10 seconds.');
    }, NO_PICTURE_MS);
  }

  private fail(code: string, message: string): void {
    this.stop();
    this.picture.set({ code, message });
  }

  private stop(): void {
    clearTimeout(this.waiting);
    if (this.handle) this.finger.letGo();
    this.handle?.close();
    this.video?.close();
    this.handle = this.video = null;
    this.pressed.clear();
    this.picture.set('opening');
  }

  protected fix(what: 'start' | 'retry' | 'choose'): void {
    if (what === 'choose') return this.picker().open.set(true);
    if (what === 'retry') return this.attempt.update((n) => n + 1);
    this.api.bootSimulator(this.udid()).then(
      // It may have been started elsewhere meanwhile.
      () => this.attempt.update((n) => n + 1),
      (e: unknown) => this.say(String(e), true),
    );
  }

  protected act(a: SimAction): void {
    switch (a) {
      case 'home':
      case 'rotate':
        this.handle?.input({ t: a });
        return;
      case 'screenshot':
        this.api.simulatorScreenshot(this.udid()).then(() => this.say('Saved to Desktop'), (e: unknown) => this.say(String(e), true));
        return;
      case 'shutdown':
        this.api.shutdownSimulator(this.udid()).catch((e: unknown) => this.say(String(e), true));
        return;
      case 'settings':
        this.sims.settings$.next();
    }
  }

  protected swapHolder(by: 'agent' | 'owner'): void {
    const asked = by === 'agent' ? this.api.takeOverSimulator(this.udid()) : this.api.handBackSimulator(this.udid());
    asked.catch((e: unknown) => this.say(String(e), true));
  }

  protected percent(n: number): string {
    return `${n * 100}%`;
  }

  protected repair(): void {
    this.repairing.set(true);
    this.api
      .repairSimulator(this.udid())
      .catch((e: unknown) => this.say(String(e), true))
      .finally(() => this.repairing.set(false));
  }

  protected say(text: string, bad = false): void {
    this.said.set({ text, bad });
    clearTimeout(this.saidTimer);
    this.saidTimer = setTimeout(() => this.said.set(null), bad ? 2 * SAVED_MS : SAVED_MS);
  }

  protected takeKeyboard(e: Event): void {
    if ((e.target as Element).closest('button')) return;
    this.keys().nativeElement.focus({ preventScroll: true });
  }

  /** A press on the picture would take the focus from the text field again. */
  protected keepKeyboard(e: Event): void {
    if (this.live()) e.preventDefault();
  }

  /** Text that no single key press stands for: composed, or picked. */
  protected typed(e?: Event): void {
    if ((e as InputEvent | undefined)?.isComposing) return;
    const field = this.keys().nativeElement;
    const s = field.value;
    field.value = '';
    if (s && this.live()) this.handle?.input({ t: 'text', s });
  }

  protected key(e: KeyboardEvent): void {
    const at = e.code || e.key;
    if (e.type === 'keyup') {
      // A release whose press was elsewhere (Tab into the picture, Enter on Hand back) is not the device's.
      const usage = this.pressed.get(at);
      if (usage === undefined) return;
      this.pressed.delete(at);
      e.preventDefault();
      e.stopPropagation();
      this.handle?.input({ t: 'key', usage, down: false });
      return;
    }
    if (!this.live()) return;
    if (e.type === 'keydown' && isPasteKey(e)) {
      e.preventDefault();
      const to = this.handle;
      this.clipboard.readText().then((s) => s && to?.input({ t: 'paste', s }), () => {});
      return;
    }
    const event = keyEvent(e);
    // A held key's repeats are the device's too: Tab must not move the focus.
    if (!event && !(e.repeat && !e.metaKey)) return;
    e.preventDefault();
    e.stopPropagation();
    if (!event) return;
    if (event.t === 'key') this.pressed.set(at, event.usage);
    this.handle?.input(event);
  }

  private pointOf(e: MouseEvent): { x: number; y: number; w: number; h: number; inside: boolean } {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const x = (e.clientX - r.left) / r.width;
    const y = (e.clientY - r.top) / r.height;
    const fit = (n: number) => Math.min(1, Math.max(0, n));
    return { x: fit(x), y: fit(y), w: r.width, h: r.height, inside: x === fit(x) && y === fit(y) };
  }

  protected down(e: PointerEvent): void {
    if (e.button !== 0 || !this.live()) return;
    // Keeps the release when it happens outside the picture.
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    const { x, y } = this.pointOf(e);
    this.finger.down({ x, y });
  }

  protected move(e: PointerEvent): void {
    if (!this.finger.held) return;
    const { x, y } = this.pointOf(e);
    this.finger.move({ x, y });
  }

  protected up(e: PointerEvent): void {
    if (!this.finger.held) return;
    const { x, y, inside } = this.pointOf(e);
    if (inside) return this.finger.up({ x, y });
    this.finger.move({ x, y });
    this.finger.letGo();
  }

  protected wheel(e: WheelEvent): void {
    if (e.ctrlKey || !this.live()) return;
    e.preventDefault();
    const { x, y, w, h } = this.pointOf(e);
    this.finger.scroll({ x, y }, e.deltaX, e.deltaY, w, h);
  }

  protected letGo(): void {
    this.pressed.clear();
    if (this.handle) this.finger.letGo();
  }
}
