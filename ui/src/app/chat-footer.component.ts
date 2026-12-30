import { HARNESSES, harnessOf } from './harness';
import { modelSize } from './local-models';
import { ChangeDetectionStrategy, Component, computed, DestroyRef, effect, ElementRef, inject, input, output, signal, untracked, viewChildren } from '@angular/core';
import { AcpConfigOption, AgentDto, HmuxApi, LocalModelDto, SettingsDto } from './api.service';
import { BUSY_HINT, MODELS } from './model';
import { EFFORTS } from './effort';
import { OptionChoice, OptionPickerComponent } from './option-picker.component';
import { canActOnCtx, ctxLevel } from './ctx';
import { CLAUDE_TAB_MODES, DEFAULT_SETTINGS, plannedStart } from './settings';
import { nextChoice, PickerCategory } from './picker-cycle';
import { GaugeRingComponent } from './gauge-ring.component';
import { VoicePillComponent } from './voice-pill.component';

/** What a not-yet-started tab's pickers offer (the adapter's own lists arrive once it starts). */
const START_CHOICES: Record<string, () => OptionChoice[]> = {
  model: () => MODELS().map((m) => ({ value: m.value, name: m.label })),
  thought_level: () => EFFORTS.map((e) => ({ value: e.value, name: e.label })),
  mode: () => CLAUDE_TAB_MODES.map((m) => ({ value: m.value, name: m.label })),
};
/** Each picker's keyboard shortcut, named in its pill's title. */
const KEY_HINTS: Record<PickerCategory, string> = { model: '⌥P', thought_level: '⌥E', mode: '⇧Tab, ⌥M' };
/** Picks made before a tab starts, per agent: category -> value (kept across footer re-creation). */
const startPicks = new Map<string, Record<string, string>>();
/** Forget every held start pick (tests). */
export function clearStartPicks(): void {
  startPicks.clear();
}
/** What an agent that is only starting was opened with, so its pills say so until it reports. */
export function openedWith(agentId: string, { model, effort }: { model: string | null; effort: string | null }): void {
  startPicks.set(agentId, { ...(model && { model }), ...(effort && { thought_level: effort }) });
}
/** localStorage key for the model/effort names the adapter last resolved (what "Default" turned out to be). */
export const RESOLVED_KEY = 'hmux.resolvedDefaults';

function loadResolved(): Partial<Record<'model' | 'effort', string>> {
  try {
    const v = JSON.parse(localStorage.getItem(RESOLVED_KEY) ?? '{}');
    return v && typeof v === 'object' ? v : {};
  } catch {
    return {};
  }
}

/**
 * The row under a Claude (ACP) tab's message box: the Model, Effort and
 * Mode pickers on the left (the adapter's `model`, `thought_level` and
 * `mode` config options; a mode pick also becomes the mode new tabs start in), the context-window pill on the right, styled like the usage
 * meter's gauges. A pick shows dimmed until the config the adapter reports
 * confirms it; if it fails the pick is dropped and `failed` carries why.
 */
@Component({
  selector: 'hmx-chat-footer',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GaugeRingComponent, OptionPickerComponent, VoicePillComponent],
  template: `
    <div class="left">
      @for (p of pickers(); track p.category) {
        <hmx-option-picker
          [label]="p.label"
          [choices]="p.choices"
          [current]="p.current"
          [fallbackName]="p.fallback"
          [pending]="p.pending"
          [disabled]="p.disabled"
          [disabledHint]="p.hint"
          [keyHint]="p.keyHint"
          [flash]="flashes()[p.category] ?? 0"
          [action]="p.action"
          [wide]="!!p.action"
          (actionPick)="openOllama()"
          (opened)="p.action && loadLocalModels()"
          (pick)="p.local ? chooseLocal(p.category, $event) : p.opt ? choose(p.opt, $event) : chooseAtStart(p.category, $event)"
        />
      }
    </div>
    <span class="voice"><hmx-voice-pill [agentId]="voiceKey() ?? id()" /></span>
    @if (pct() !== null) {
      @if (actionable()) {
        <span class="ctx-wrap">
          <button type="button" class="hmx-pill ctx act" aria-haspopup="menu" [attr.aria-expanded]="menuOpen()" [attr.data-level]="level()" [attr.title]="label() + '. Click for options'" [attr.aria-label]="label()" (click)="menuOpen.set(!menuOpen())">
            <hmx-gauge-ring [pct]="pct()!" />
            <span class="pct">{{ pct() }}%</span>
            <span class="label">Context</span>
          </button>
          @if (menuOpen()) {
            <div class="menu" role="menu">
              @if (canCompact()) {
                <button type="button" role="menuitem" [disabled]="busy()" (click)="pickCompact()">Compact</button>
              }
              <button type="button" role="menuitem" [disabled]="busy()" (click)="pickHandoff()">New session with handoff</button>
            </div>
          }
        </span>
      } @else {
        <span class="hmx-pill ctx" [attr.data-level]="level()" [attr.title]="label()" [attr.aria-label]="label()">
          <hmx-gauge-ring [pct]="pct()!" />
          <span class="pct">{{ pct() }}%</span>
          <span class="label">Context</span>
        </span>
      }
    }
  `,
  styles: `
    /* A container, so a narrow pane (a split) can drop the Context word; the pickers shrink (names ellipsise) and wrap rather than overlap. */
    :host { container-type: inline-size; display: flex; align-items: center; justify-content: space-between; gap: 8px; min-width: 0; margin-top: 6px; }
    .left { flex: 0 1 auto; display: flex; flex-wrap: wrap; align-items: center; gap: 6px 8px; min-width: 0; }
    .ctx, .ctx-wrap { flex: none; }
    .voice { flex: none; display: flex; margin-left: auto; }
    .voice ~ .ctx, .voice ~ .ctx-wrap { margin-left: 0; }
    @container (max-width: 420px) { .label { display: none; } }
    .ctx { margin-left: auto; gap: 6px; }
    .ctx-wrap { position: relative; margin-left: auto; display: flex; }
    .ctx-wrap .ctx { margin-left: 0; }
    .ctx.act { cursor: pointer; }
    .ctx.act:hover { border-color: var(--lvl); }
    .menu { position: absolute; right: 0; bottom: calc(100% + 6px); z-index: 10; display: flex; flex-direction: column; min-width: 190px; padding: 4px; background: var(--surface); border: 1px solid var(--border); border-radius: 8px; }
    .menu button { text-align: left; padding: 6px 10px; border: 0; border-radius: 6px; background: none; color: var(--text); font: inherit; cursor: pointer; }
    .menu button:hover:not(:disabled) { background: var(--hover); }
    .menu button:disabled { color: var(--text-3); cursor: default; }
    /* Not interactive: no hover border. */
    .ctx:not(.act):hover { border-color: var(--border); }
    .ctx { --lvl: var(--text); }
    .ctx[data-level='warn'] { --lvl: var(--st-needs-you); }
    .ctx[data-level='crit'] { --lvl: var(--danger); }
    .pct { color: var(--text); font-variant-numeric: tabular-nums; }
    .ctx[data-level='warn'] .pct, .ctx[data-level='crit'] .pct { color: var(--lvl); }
    .label { color: var(--text-3); }
  `,
})
export class ChatFooterComponent {
  /** Null: there is none yet (`held`). */
  readonly agent = input.required<AgentDto | null>();
  /** Whose dictation the mic starts; the agent's own when not given. */
  readonly voiceKey = input<string | null>(null);
  /** Off for a planner: it only reads, so there is no mode to pick. */
  readonly modes = input(true);
  /** No agent yet: what one will start with. A pick is the parent's to keep (`picked`). */
  readonly held = input<{ model: string | null; effort: string | null } | null>(null);
  readonly picked = output<{ category: 'model' | 'thought_level'; value: string }>();
  protected readonly id = computed(() => this.agent()?.id ?? '');
  /** The session config options the adapter reported (empty before it starts). */
  readonly config = input<AcpConfigOption[]>([]);
  /** The tab is mid-turn: compacting and handoff wait. */
  readonly busy = input(false);
  /** The tab is starting: config can't be set yet (a mid-turn pick is held until the turn ends). */
  readonly starting = input(false);
  /** A pick the adapter refused, as a sentence for the pane's notice line. */
  readonly failed = output<string>();
  /** Compact the conversation (`/compact`). */
  readonly compact = output<void>();
  /** Start a new session seeded with a brief from this one. */
  readonly handoff = output<void>();

  protected readonly menuOpen = signal(false);
  /** A Codex or Grok tab: nothing of Claude's shows or is remembered. */
  private readonly harness = computed(() => {
    const a = this.agent();
    return a && harnessOf(a);
  });
  /** The saved defaults, to name what a not-yet-started tab will use. */
  private readonly settings = signal<SettingsDto | null>(null);
  /** The last real model/effort names a started tab reported, to name "Default" before a tab starts. */
  private readonly resolved = signal(loadResolved());
  private readonly host = inject(ElementRef<HTMLElement>);

  private readonly api = inject(HmuxApi);
  /** Picks awaiting confirmation: option id -> picked value. */
  private readonly picks = signal<Record<string, string>>({});
  /** Picks made before the tab started (see `startPicks`). */
  private readonly atStart = signal<Record<string, string>>({});
  /** Per category, bumped by each keyboard cycle so that pill flashes. */
  protected readonly flashes = signal<Record<string, number>>({});
  private readonly pickerEls = viewChildren(OptionPickerComponent);

  /** This Mac's models, for a Local tab's picker. */
  private readonly localModels = signal<LocalModelDto[]>([]);
  /** A Local pick the tab's row doesn't show yet. */
  private readonly localPicks = signal<Partial<Record<'model' | 'mode', string>>>({});
  private readonly isLocal = computed(() => this.harness()?.id === 'local');

  constructor() {
    effect(() => {
      this.id();
      if (this.isLocal()) untracked(() => this.loadLocalModels());
    });
    // The tab's row caught up (or moved elsewhere): it is what shows.
    effect(() => {
      this.agent()?.acpModel;
      this.agent()?.acpMode;
      this.localPicks.set({});
    });
    const close = (e: Event) => {
      if (e instanceof KeyboardEvent ? e.key === 'Escape' : !this.host.nativeElement.contains(e.target as Node)) this.menuOpen.set(false);
    };
    document.addEventListener('keydown', close);
    document.addEventListener('click', close);
    inject(DestroyRef).onDestroy(() => {
      document.removeEventListener('keydown', close);
      document.removeEventListener('click', close);
    });
    effect(() => this.atStart.set(startPicks.get(this.id()) ?? {}));
    void this.api.getSettings().then((s) => this.settings.set(s)).catch(() => {});
    const unSettings = this.api.onSettingsChanged((s) => this.settings.set(s));
    inject(DestroyRef).onDestroy(() => void unSettings.then((f) => f()));
    // The adapter refused a pick: drop the dimmed values and say why.
    const un = this.api.onAcpConfigError((e) => {
      if (e.agentId !== this.id()) return;
      const picked = this.config().filter((o) => o.id in this.picks());
      this.picks.set({});
      const what = picked.map((o) => o.name).join(' and ') || 'the setting';
      this.failed.emit(`Couldn't change ${what}: ${e.message}`);
    });
    inject(DestroyRef).onDestroy(() => void un.then((f) => f()));
    // Whatever the adapter reports next settles every pick.
    effect(() => {
      const cfg = this.config();
      this.picks.set({});
      // Started: the adapter's own config now names what the tab runs with.
      if (cfg.length) startPicks.delete(untracked(this.id));
      const next = { ...untracked(this.resolved) };
      // Claude's "last model" memory: a Codex or Grok tab's models must not overwrite it.
      if (this.harness()) return;
      for (const [category, key] of [['model', 'model'], ['thought_level', 'effort']] as const) {
        const o = cfg.find((x) => x.category === category);
        const name = o?.options.find((c) => c.value === o.current)?.name;
        if (name && o!.current !== 'default' && name.toLowerCase() !== 'default') next[key] = name;
      }
      if (next.model !== untracked(this.resolved).model || next.effort !== untracked(this.resolved).effort) {
        this.resolved.set(next);
        try {
          localStorage.setItem(RESOLVED_KEY, JSON.stringify(next));
        } catch {}
      }
    });
  }

  protected loadLocalModels(): void {
    this.api
      .localModels()
      .then((m) => this.localModels.set(m))
      // The pane's notice says why when a message can't be sent.
      .catch(() => this.localModels.set([]));
  }

  protected openOllama(): void {
    void this.api.openOllama().catch((e: unknown) => this.failed.emit(`Couldn't open Ollama: ${e instanceof Error ? e.message : String(e)}`));
  }

  /** A Local tab's model or mode: hmux's own, not OpenCode's options. */
  protected async chooseLocal(category: string, value: string): Promise<void> {
    // Unchanged: nothing would come back to settle the pick.
    if (this.pickers().find((p) => p.category === category)?.current === value) return;
    const key = category === 'mode' ? 'mode' : 'model';
    this.localPicks.update((p) => ({ ...p, [key]: value }));
    try {
      await this.api.acpSetConfig(this.id(), key, key === 'model' ? `ollama/${value}` : value, false);
    } catch (e) {
      this.localPicks.update(({ [key]: _, ...rest }) => rest);
      this.failed.emit(`Couldn't change the ${key}: ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  private localPickers() {
    const agent = this.agent();
    const settings = this.settings();
    const picks = this.localPicks();
    const models = this.localModels();
    // Both restart OpenCode: not mid-reply.
    const base = { local: true, opt: undefined, disabled: this.starting() || this.busy(), hint: BUSY_HINT };
    return [
      {
        ...base,
        category: 'model' as const,
        label: 'Model',
        choices: models.map((m) => ({ value: m.id, name: m.name, detail: `${m.vision ? 'images' : 'text only'} · ${modelSize(m.size)}` })),
        current: picks.model ?? agent?.acpModel ?? settings?.localModel ?? models[0]?.id ?? '',
        fallback: agent?.acpModel ?? settings?.localModel ?? 'Model',
        pending: picks.model !== undefined,
        keyHint: KEY_HINTS.model,
        action: 'Get more models in Ollama',
      },
      {
        ...base,
        category: 'mode' as const,
        label: 'Mode',
        choices: HARNESSES.local.modes.map((m) => ({ value: m.value, name: m.label })),
        current: picks.mode ?? agent?.acpMode ?? settings?.localMode ?? HARNESSES.local.defaultMode,
        fallback: 'Ask first',
        pending: picks.mode !== undefined,
        keyHint: KEY_HINTS.mode,
        action: '',
      },
    ];
  }

  protected readonly pickers = computed(() => {
    return this.allPickers().filter((p) => p.category !== 'mode' || this.modes());
  });
  private readonly allPickers = computed(() => {
    if (this.isLocal()) return this.localPickers();
    const held = this.held();
    const saved = this.settings() ?? DEFAULT_SETTINGS;
    const settings = held ? { ...saved, defaultModel: held.model ?? saved.defaultModel, claudeEffort: held.effort ?? saved.claudeEffort } : this.settings();
    const cfg = this.config();
    const picks = this.picks();
    const atStart = this.atStart();
    const mk = (category: PickerCategory, label: string, key: 'model' | 'effort' | 'mode', beforeStart = true) => {
      const opt = cfg.find((o) => o.category === category);
      // A Codex or Grok tab has no Claude defaults to show before its adapter reports its own options.
      if (this.harness() && !cfg.length) return null;
      if (cfg.length ? !opt : !beforeStart) return null;
      const pick = opt ? picks[opt.id] : undefined;
      const notStarted = cfg.length === 0;
      const planned = plannedStart(settings);
      const known = this.resolved();
      if (planned.model === 'Default' && known.model) planned.model = known.model;
      if (planned.effort === 'Default' && known.effort) planned.effort = known.effort;
      return {
        local: false,
        action: '',
        fallback: notStarted ? planned[key] : 'Default',
        category,
        label,
        opt,
        choices: opt?.options ?? START_CHOICES[category]?.() ?? [],
        current: pick ?? opt?.current ?? (held ? (category === 'model' ? held.model : category === 'thought_level' ? held.effort : null) : atStart[category]) ?? '',
        pending: pick !== undefined,
        disabled: this.starting(),
        hint: BUSY_HINT,
        keyHint: KEY_HINTS[category],
      };
    };
    return [mk('model', 'Model', 'model'), mk('thought_level', 'Effort', 'effort'), mk('mode', 'Mode', 'mode')].filter((p) => p !== null);
  });

  /** Step a picker to its next value (⇧Tab mode, ⌥E effort): this tab only, never the saved default. */
  cycle(category: PickerCategory): void {
    const p = this.pickers().find((x) => x.category === category);
    if (!p || p.disabled) return;
    // Before a pick, a not-yet-started tab shows what it will start with (by name): cycle from that.
    const current = p.current || (p.choices.find((c) => c.name === p.fallback)?.value ?? '');
    const next = nextChoice(category, p.choices, current);
    if (next === null) return;
    this.flashes.update((f) => ({ ...f, [category]: (f[category] ?? 0) + 1 }));
    if (p.local) void this.chooseLocal(category, next);
    else if (p.opt) void this.choose(p.opt, next, false);
    else void this.chooseAtStart(category, next);
  }
  /** Open a picker's list (⌥P, ⌥M, ⌘K); does nothing while it is disabled or already open. */
  open(category: PickerCategory): void {
    const i = this.pickers().findIndex((x) => x.category === category);
    const el = i < 0 ? undefined : this.pickerEls()[i];
    if (el && !el.open()) el.toggle();
  }

  protected async choose(opt: AcpConfigOption, value: string, remember = true): Promise<void> {
    // Compare with what the pill shows: a pick held mid-turn may differ from the adapter's current
    // value, and going back to that value must still replace the held pick.
    if (value === (this.picks()[opt.id] ?? opt.current)) return;
    this.picks.update((p) => ({ ...p, [opt.id]: value }));
    try {
      await this.api.acpSetConfig(this.id(), opt.id, value, remember);
    } catch (e) {
      this.picks.update(({ [opt.id]: _, ...rest }) => rest);
      this.failed.emit(`Couldn't change ${opt.name}: ${e instanceof Error ? e.message : String(e)}`);
    }
  }
  /** A pick before the tab starts: held by hmux and applied when the adapter starts. */
  protected async chooseAtStart(category: string, value: string): Promise<void> {
    if (this.held()) {
      if (category === 'model' || category === 'thought_level') this.picked.emit({ category, value });
      return;
    }
    const id = this.id();
    const prev = this.atStart();
    const next = { ...prev, [category]: value };
    startPicks.set(id, next);
    this.atStart.set(next);
    try {
      await this.api.acpSetStartPick(id, category, value);
    } catch (e) {
      startPicks.set(id, prev);
      this.atStart.set(prev);
      this.failed.emit(`Couldn't change that: ${e instanceof Error ? e.message : String(e)}`);
    }
  }
  /** Whether the tab's agent knows `/compact`. */
  readonly canCompact = input(true);
  /** Whole percent, or null until the first usage is reported. */
  protected readonly pct = computed(() => {
    const a = this.agent();
    const p = a?.contextPct;
    return a?.kind === 'acp' && typeof p === 'number' && Number.isFinite(p) ? Math.round(p) : null;
  });
  protected readonly level = computed(() => {
    const l = ctxLevel(this.pct() ?? 0);
    return l === 'danger' ? 'crit' : l;
  });
  protected readonly label = computed(() => `Context window: ${this.pct()}% used`);
  protected readonly actionable = computed(() => canActOnCtx(this.pct()));
  protected pickCompact(): void {
    this.menuOpen.set(false);
    this.compact.emit();
  }
  protected pickHandoff(): void {
    this.menuOpen.set(false);
    this.handoff.emit();
  }
}
