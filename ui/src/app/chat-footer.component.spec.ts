import { TestBed } from '@angular/core/testing';
import { By } from '@angular/platform-browser';
import { Component, signal } from '@angular/core';
import { AcpConfigOption, AgentDto, HmuxApi, SettingsDto } from './api.service';
import { setClaudeModels } from './model';
import { DEFAULT_SETTINGS } from './settings';
import { ChatFooterComponent, RESOLVED_KEY, clearStartPicks } from './chat-footer.component';

@Component({
  imports: [ChatFooterComponent],
  template: `<hmx-chat-footer [agent]="agent()" [config]="config()" [busy]="busy()" [canCompact]="canCompact()" [starting]="starting()" (failed)="errors.push($event)" (compact)="events.push('compact')" (handoff)="events.push('handoff')" />`,
})
class Host {
  agent = signal<AgentDto>({ id: 'a1', name: 'Claude', status: 'idle', kind: 'acp' });
  config = signal<AcpConfigOption[]>([]);
  busy = signal(false);
  readonly canCompact = signal(true);
  starting = signal(false);
  errors: string[] = [];
  events: string[] = [];
}

const CFG: AcpConfigOption[] = [
  { id: 'model', name: 'Model', category: 'model', current: 'opus', options: [{ value: 'default', name: 'Default' }, { value: 'opus', name: 'Opus' }] },
  { id: 'effort', name: 'Effort', category: 'thought_level', current: 'medium', options: [{ value: 'low', name: 'Low' }, { value: 'medium', name: 'Medium' }] },
  { id: 'mode', name: 'Mode', category: 'mode', current: 'default', options: [{ value: 'default', name: 'Manual' }, { value: 'bypassPermissions', name: 'Bypass permissions' }] },
  { id: 'agent', name: 'Agent', category: null, current: 'x', options: [{ value: 'x', name: 'X' }] },
];
let fireError: (e: { agentId: string; message: string }) => void = () => {};
let settings: SettingsDto = { ...DEFAULT_SETTINGS };
let fireSettings: (s: SettingsDto) => void = () => {};
const api = {
  getSettings: vi.fn(async () => settings),
  onSettingsChanged: vi.fn((cb: (s: SettingsDto) => void) => ((fireSettings = cb), Promise.resolve(() => {}))),
  acpSetConfig: vi.fn().mockResolvedValue(undefined),
  acpSetStartPick: vi.fn().mockResolvedValue(undefined),
  localModels: vi.fn(async () => [
    { id: 'gemma4:26b', name: 'gemma4:26b', size: 16_000_000_000, vision: true, thinking: true },
    { id: 'qwen3:14b', name: 'qwen3:14b', size: 10_000_000_000, vision: false, thinking: false },
  ]),
  openOllama: vi.fn().mockResolvedValue(undefined),
  onAcpConfigError: vi.fn((cb: (e: { agentId: string; message: string }) => void) => ((fireError = cb), Promise.resolve(() => {}))),
};
beforeEach(() => {
  localStorage.removeItem(RESOLVED_KEY);
  clearStartPicks();
  settings = { ...DEFAULT_SETTINGS };
  api.acpSetConfig.mockReset().mockResolvedValue(undefined);
  api.acpSetStartPick.mockReset().mockResolvedValue(undefined);
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
});

async function setup(pct: number | null | undefined, kind: AgentDto['kind'] = 'acp', busy = false) {
  const f = TestBed.createComponent(Host);
  f.componentInstance.busy.set(busy);
  f.componentInstance.agent.set({ id: 'a1', name: 'Claude', status: 'idle', kind, contextPct: pct });
  f.detectChanges();
  await f.whenStable();
  const el = f.nativeElement as HTMLElement;
  return { f, el, host: f.componentInstance, pill: () => el.querySelector<HTMLElement>('.ctx'), items: () => Array.from(el.querySelectorAll<HTMLButtonElement>('[role=menuitem]')) };
}

describe('ChatFooterComponent', () => {
  it('shows percent, label and aria-label like the usage meter gauge', async () => {
    const { pill, el } = await setup(28);
    expect(pill()!.classList).toContain('hmx-pill');
    expect(pill()!.querySelector('.pct')!.textContent).toBe('28%');
    expect(pill()!.querySelector('.label')!.textContent).toBe('Context');
    expect(pill()!.getAttribute('aria-label')).toBe('Context window: 28% used');
    expect(pill()!.getAttribute('title')).toBe('Context window: 28% used');
    expect(el.querySelectorAll('.ctx svg.ring').length).toBe(1);
    expect(pill()!.querySelector('.fill')!.getAttribute('stroke-dasharray')).toMatch(/^10\.5\d /);
  });

  it('levels: ok, warn from 70, crit from 90', async () => {
    const lvl = async (p: number) => (await setup(p)).pill()!.dataset['level'];
    expect(await lvl(69)).toBe('ok');
    expect(await lvl(70)).toBe('warn');
    expect(await lvl(89)).toBe('warn');
    expect(await lvl(90)).toBe('crit');
  });

  it('0% is shown', async () => {
    expect((await setup(0)).pill()!.querySelector('.pct')!.textContent).toBe('0%');
  });

  it('hidden until a usage is reported', async () => {
    expect((await setup(null)).pill()).toBeNull();
    expect((await setup(undefined)).pill()).toBeNull();
  });

  it('a Codex tab shows its context too; Compact only when its agent has it', async () => {
    const { f, el, pill, items } = await setup(75);
    f.componentInstance.agent.set({ id: 'a1', name: 'Codex', status: 'idle', kind: 'acp', acpAgent: 'codex', contextPct: 75 });
    f.componentInstance.canCompact.set(false);
    f.detectChanges();
    expect(pill()!.querySelector('.pct')!.textContent).toBe('75%');
    pill()!.click();
    f.detectChanges();
    expect(items().map((b) => b.textContent!.trim())).toEqual(['New session with handoff']);
    f.componentInstance.canCompact.set(true);
    f.detectChanges();
    expect(el.querySelectorAll('[role=menuitem]').length).toBe(2);
  });

  it('only for acp tabs', async () => {
    expect((await setup(28, 'claude')).pill()).toBeNull();
  });

  describe('model and effort pickers', () => {
    async function withCfg(config: AcpConfigOption[], busy = false) {
      const r = await setup(null);
      r.f.componentInstance.config.set(config);
      r.f.componentInstance.busy.set(busy);
      r.f.detectChanges();
      await r.f.whenStable();
      const pills = () => Array.from(r.el.querySelectorAll<HTMLElement>('hmx-option-picker .hmx-pill'));
      return { ...r, pills };
    }

    it('show the current names from config: model, effort, mode; other categories are ignored', async () => {
      const { pills } = await withCfg(CFG);
      expect(pills().map((p) => p.textContent!.trim())).toEqual(['Opus', 'Medium', 'Manual']);
    });

    it('picking a permission mode calls acpSetConfig with the mode', async () => {
      const { f, pills, el } = await withCfg(CFG);
      pills()[2].click();
      f.detectChanges();
      el.querySelector<HTMLElement>('[data-value="bypassPermissions"]')!.click();
      f.detectChanges();
      await f.whenStable();
      expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'mode', 'bypassPermissions', true);
    });

    it('before config: enabled pickers name what the tab will start with', async () => {
      const { pills } = await withCfg([]);
      expect(pills().map((p) => p.textContent!.trim())).toEqual(['Default', 'Default', 'Manual']);
      for (const p of pills()) expect((p as HTMLButtonElement).disabled).toBe(false);
    });

    it('before config: a pick is held as a start pick and shown', async () => {
      const { f, pills, el } = await withCfg([]);
      pills()[2].click();
      f.detectChanges();
      el.querySelector<HTMLElement>('[data-value="plan"]')!.click();
      f.detectChanges();
      await f.whenStable();
      expect(api.acpSetStartPick).toHaveBeenCalledWith('a1', 'mode', 'plan');
      expect(api.acpSetConfig).not.toHaveBeenCalled();
      expect(pills()[2].textContent!.trim()).toBe('Plan');
    });

    it('while starting: pickers are disabled', async () => {
      const { f, pills } = await withCfg([]);
      f.componentInstance.starting.set(true);
      f.detectChanges();
      for (const p of pills()) expect((p as HTMLButtonElement).disabled).toBe(true);
    });

    it('a codex tab before config shows no pickers: Claude defaults are not its models', async () => {
      settings = { ...DEFAULT_SETTINGS, defaultModel: 'claude-sonnet-5-5', claudeEffort: 'xhigh', claudeMode: 'plan' };
      const r = await setup(null);
      r.f.componentInstance.agent.set({ id: 'c1', name: 'Codex', status: 'idle', kind: 'acp', acpAgent: 'codex' });
      r.f.detectChanges();
      await r.f.whenStable();
      expect(r.el.querySelectorAll('hmx-option-picker').length).toBe(0);
    });

    it('a codex tab names its own models and never saves them as Claude\'s last model', async () => {
      localStorage.setItem(RESOLVED_KEY, JSON.stringify({ model: 'Opus', effort: 'High' }));
      const r = await setup(null);
      r.f.componentInstance.agent.set({ id: 'c1', name: 'Codex', status: 'idle', kind: 'acp', acpAgent: 'codex' });
      r.f.componentInstance.config.set([
        { id: 'model', name: 'Model', category: 'model', current: 'gpt-6-luna', options: [{ value: 'gpt-6-luna', name: 'gpt-6-luna' }] },
        { id: 'mode', name: 'Mode', category: 'mode', current: 'agent', options: [{ value: 'agent', name: 'Agent' }] },
      ]);
      r.f.detectChanges();
      await r.f.whenStable();
      const pills = Array.from(r.el.querySelectorAll<HTMLElement>('hmx-option-picker .hmx-pill')).map((p) => p.textContent!.trim());
      expect(pills).toEqual(['gpt-6-luna', 'Agent']);
      expect(JSON.parse(localStorage.getItem(RESOLVED_KEY)!)).toEqual({ model: 'Opus', effort: 'High' });
    });

    it('before config the pickers show the saved default model, effort and mode, and follow a settings change', async () => {
      settings = { ...DEFAULT_SETTINGS, defaultModel: 'claude-sonnet-5-5', claudeEffort: 'xhigh', claudeMode: 'plan' };
      const { pills, f } = await withCfg([]);
      expect(pills().map((p) => p.textContent!.trim())).toEqual(['Sonnet 5.5', 'Extra high', 'Plan']);
      fireSettings({ ...DEFAULT_SETTINGS, defaultModel: 'claude-haiku-5-5', claudeEffort: 'low', claudeMode: 'auto' });
      f.detectChanges();
      await f.whenStable();
      expect(pills().map((p) => p.textContent!.trim())).toEqual(['Haiku 5.5', 'Low', 'Auto']);
    });

    it('before config, a saved full id reads as the name of the alias Claude Code lists', async () => {
      setClaudeModels([{ value: 'haiku', name: 'Haiku 5.5' }]);
      settings = { ...DEFAULT_SETTINGS, defaultModel: 'claude-haiku-5-5' };
      const { pills } = await withCfg([]);
      expect(pills()[0].textContent!.trim()).toBe('Haiku 5.5');
    });

    it('before config, "Default" model/effort show what a started tab last resolved to', async () => {
      localStorage.setItem(RESOLVED_KEY, JSON.stringify({ model: 'Opus 5.5', effort: 'High' }));
      const { pills } = await withCfg([]);
      expect(pills().map((p) => p.textContent!.trim())).toEqual(['Opus 5.5', 'High', 'Manual']);
    });

    it('a started tab records its resolved model and effort for the next new tab', async () => {
      await withCfg(CFG);
      expect(JSON.parse(localStorage.getItem(RESOLVED_KEY)!)).toEqual({ model: 'Opus', effort: 'Medium' });
    });

    it('a picker is hidden when its option is absent', async () => {
      const { pills } = await withCfg([CFG[1]]);
      expect(pills().map((p) => p.textContent!.trim())).toEqual(['Medium']);
    });

    it('picking calls acpSetConfig with the option id and value', async () => {
      const { f, pills, el } = await withCfg(CFG);
      pills()[0].click();
      f.detectChanges();
      el.querySelector<HTMLElement>('[data-value="default"]')!.click();
      f.detectChanges();
      await f.whenStable();
      expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'model', 'default', true);
      // Optimistic: shown dimmed until the config event confirms.
      expect(pills()[0].textContent!.trim()).toBe('Default');
      expect(pills()[0].classList).toContain('pending');
      f.componentInstance.config.set([{ ...CFG[0], current: 'default' }, CFG[1]]);
      f.detectChanges();
      expect(pills()[0].classList).not.toContain('pending');
    });

    it('a failed pick reverts and reports the error', async () => {
      api.acpSetConfig.mockRejectedValue('Finish or stop the current task first');
      const { f, pills, el } = await withCfg(CFG);
      pills()[1].click();
      f.detectChanges();
      el.querySelector<HTMLElement>('[data-value="low"]')!.click();
      f.detectChanges();
      await f.whenStable();
      f.detectChanges();
      expect(pills()[1].textContent!.trim()).toBe('Medium');
      expect(pills()[1].classList).not.toContain('pending');
      expect(f.componentInstance.errors).toEqual(["Couldn't change Effort: Finish or stop the current task first"]);
    });

    it('an adapter error event reverts the dimmed pick and reports it; another agent is ignored', async () => {
      const { f, pills, el } = await withCfg(CFG);
      pills()[0].click();
      f.detectChanges();
      el.querySelector<HTMLElement>('[data-value="default"]')!.click();
      f.detectChanges();
      await f.whenStable();
      expect(pills()[0].classList).toContain('pending');
      fireError({ agentId: 'other', message: 'x' });
      f.detectChanges();
      expect(pills()[0].classList).toContain('pending');
      fireError({ agentId: 'a1', message: 'Invalid value for config option model' });
      f.detectChanges();
      expect(pills()[0].textContent!.trim()).toBe('Opus');
      expect(pills()[0].classList).not.toContain('pending');
      expect(f.componentInstance.errors).toEqual(["Couldn't change Model: Invalid value for config option model"]);
    });

    it('stay enabled mid-turn: a pick is held and goes out when the turn ends', async () => {
      const { pills } = await withCfg(CFG, true);
      for (const p of pills()) expect((p as HTMLButtonElement).disabled).toBe(false);
    });

    it('are disabled while the tab is starting, with the busy hint', async () => {
      const { f, pills } = await withCfg(CFG);
      f.componentInstance.starting.set(true);
      f.detectChanges();
      for (const p of pills()) {
        expect((p as HTMLButtonElement).disabled).toBe(true);
        expect(p.getAttribute('title')).toBe('Finish or stop the current task first');
      }
    });

    it('effort choices follow a config event that replaces them', async () => {
      const { f, pills, el } = await withCfg(CFG);
      f.componentInstance.config.set([CFG[0], { ...CFG[1], current: 'high', options: [{ value: 'high', name: 'High' }, { value: 'max', name: 'Max' }] }]);
      f.detectChanges();
      pills()[1].click();
      f.detectChanges();
      expect(pills()[1].textContent!.trim()).toBe('High');
      expect(Array.from(el.querySelectorAll('[role=option]')).map((o) => o.getAttribute('data-value'))).toEqual(['high', 'max']);
    });
  });

  describe('ctx menu', () => {
    it('below 70% the pill is plain text, not a button', async () => {
      const { pill } = await setup(69);
      expect(pill()!.tagName).toBe('SPAN');
      expect(pill()!.getAttribute('aria-haspopup')).toBeNull();
    });

    it('at 70% it is a menu button; click opens Compact and handoff', async () => {
      const { f, pill, items } = await setup(70);
      expect(pill()!.tagName).toBe('BUTTON');
      expect(pill()!.getAttribute('aria-haspopup')).toBe('menu');
      expect(items().length).toBe(0);
      pill()!.click();
      f.detectChanges();
      expect(items().map((i) => i.textContent!.trim())).toEqual(['Compact', 'New session with handoff']);
    });

    it('Compact emits compact and closes', async () => {
      const { f, pill, items, host } = await setup(80);
      pill()!.click();
      f.detectChanges();
      items()[0].click();
      f.detectChanges();
      expect(host.events).toEqual(['compact']);
      expect(items().length).toBe(0);
    });

    it('handoff emits handoff and closes', async () => {
      const { f, pill, items, host } = await setup(100);
      pill()!.click();
      f.detectChanges();
      items()[1].click();
      f.detectChanges();
      expect(host.events).toEqual(['handoff']);
      expect(items().length).toBe(0);
    });

    it('both items are disabled while the tab is busy', async () => {
      const { f, pill, items, host } = await setup(80, 'acp', true);
      pill()!.click();
      f.detectChanges();
      expect(items().every((i) => i.disabled)).toBe(true);
      items()[0].click();
      expect(host.events).toEqual([]);
    });

    it('Esc and an outside click close the menu', async () => {
      const { f, pill, items } = await setup(80);
      pill()!.click();
      f.detectChanges();
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
      f.detectChanges();
      expect(items().length).toBe(0);
      pill()!.click();
      f.detectChanges();
      document.body.click();
      f.detectChanges();
      expect(items().length).toBe(0);
    });
  });
});

describe('ChatFooterComponent keyboard cycle and open', () => {
  const MODES = { ...CFG[2], options: [{ value: 'default', name: 'Manual' }, { value: 'acceptEdits', name: 'Accept edits' }, { value: 'plan', name: 'Plan' }, { value: 'bypassPermissions', name: 'Bypass permissions' }] };
  async function withCfg(config: AcpConfigOption[], starting = false) {
    const r = await setup(null);
    r.f.componentInstance.config.set(config);
    r.f.componentInstance.starting.set(starting);
    r.f.detectChanges();
    await r.f.whenStable();
    const footer = r.f.debugElement.query(By.directive(ChatFooterComponent)).componentInstance as ChatFooterComponent;
    const pills = () => Array.from(r.el.querySelectorAll<HTMLButtonElement>('hmx-option-picker .hmx-pill'));
    const settle = async () => {
      r.f.detectChanges();
      await r.f.whenStable();
    };
    return { ...r, footer, pills, settle };
  }

  it('cycle mode after start sets the next mode without saving it as the default', async () => {
    const { footer, settle } = await withCfg([CFG[0], CFG[1], MODES]);
    footer.cycle('mode');
    await settle();
    expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'mode', 'acceptEdits', false);
  });

  it('cycling mid-turn keeps going from the held pick, back to the current mode', async () => {
    const { f, footer, settle } = await withCfg([CFG[0], CFG[1], MODES]);
    f.componentInstance.busy.set(true);
    await settle();
    for (let i = 0; i < 3; i++) {
      footer.cycle('mode');
      await settle();
    }
    expect(api.acpSetConfig.mock.calls.map((c) => c[2])).toEqual(['acceptEdits', 'plan', 'default']);
  });

  it('cycle effort after start wraps to the lowest, not saved', async () => {
    const { footer, settle } = await withCfg(CFG);
    footer.cycle('thought_level');
    await settle();
    expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'effort', 'low', false);
  });

  it('cycle mode before start holds a start pick', async () => {
    const { footer, settle, pills } = await withCfg([]);
    footer.cycle('mode');
    await settle();
    expect(api.acpSetStartPick).toHaveBeenCalledWith('a1', 'mode', 'acceptEdits');
    expect(pills()[2].textContent!.trim()).toBe('Accept edits');
  });

  it('cycle while starting does nothing', async () => {
    const { footer, settle } = await withCfg([], true);
    footer.cycle('mode');
    footer.cycle('thought_level');
    await settle();
    expect(api.acpSetStartPick).not.toHaveBeenCalled();
    expect(api.acpSetConfig).not.toHaveBeenCalled();
  });

  it('cycle with nothing to move to makes no call', async () => {
    const { footer, settle } = await withCfg(CFG);
    footer.cycle('mode');
    await settle();
    expect(api.acpSetConfig).not.toHaveBeenCalled();
  });

  it('a click pick still saves (remember true)', async () => {
    const { f, pills, el, settle } = await withCfg(CFG);
    pills()[2].click();
    f.detectChanges();
    el.querySelector<HTMLElement>('[data-value="bypassPermissions"]')!.click();
    await settle();
    expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'mode', 'bypassPermissions', true);
  });

  it('open(model) opens the Model picker; not while starting', async () => {
    const { footer, settle, el } = await withCfg(CFG);
    footer.open('model');
    await settle();
    expect(el.querySelector('[role=listbox]')?.getAttribute('aria-label')).toBe('Model');
    const s = await withCfg([], true);
    s.footer.open('model');
    await s.settle();
    expect(s.el.querySelector('[role=listbox]')).toBeNull();
  });

  it('a cycled pill flashes', async () => {
    const { footer, settle, pills } = await withCfg([CFG[0], CFG[1], MODES]);
    expect(pills()[2].classList).not.toContain('flash');
    footer.cycle('mode');
    await settle();
    expect(pills()[2].classList).toContain('flash');
  });

  it('pill titles name their keys', async () => {
    const { pills } = await withCfg(CFG);
    expect(pills().map((p) => p.getAttribute('title'))).toEqual(['Model (⌥P)', 'Effort (⌥E)', 'Mode (⇧Tab, ⌥M)']);
  });
});

describe('a Local tab’s footer', () => {
  async function local(over: Partial<AgentDto> = {}, config: AcpConfigOption[] = []) {
    const f = TestBed.createComponent(Host);
    f.componentInstance.agent.set({ id: 'a1', name: 'Local', status: 'idle', kind: 'acp', acpAgent: 'local', acpModel: 'gemma4:26b', acpMode: 'ask', ...over });
    f.componentInstance.config.set(config);
    const settle = async () => {
      f.detectChanges();
      await new Promise((r) => setTimeout(r));
      f.detectChanges();
    };
    await settle();
    const el = f.nativeElement as HTMLElement;
    const pills = () => Array.from(el.querySelectorAll<HTMLButtonElement>('.opt-btn'));
    const options = () => Array.from(el.querySelectorAll<HTMLElement>('[role=option]'));
    return { f, el, settle, pills, options };
  }

  it('shows its model and mode, not OpenCode’s Build and Plan', async () => {
    const t = await local({}, [{ id: 'mode', name: 'Session Mode', category: 'mode', current: 'build', options: [{ value: 'build', name: 'Build' }] }]);
    expect(t.pills().map((p) => p.textContent!.trim())).toEqual(['gemma4:26b', 'Ask first']);
  });

  it('lists the models on this Mac with what each takes, and picks one', async () => {
    const t = await local();
    t.pills()[0].click();
    await t.settle();
    const part = (sel: string) => t.options().map((o) => o.querySelector(sel)!.textContent!.trim());
    expect(part('.label')).toEqual(['gemma4:26b', 'qwen3:14b']);
    expect(part('.detail')).toEqual(['images · 15 GB', 'text only · 9.3 GB']);
    expect(part('.check')).toEqual(['✓', '']);
    expect(t.el.textContent).toContain('Get more models in Ollama');
    t.options()[1].click();
    await t.settle();
    expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'model', 'ollama/qwen3:14b', false);
  });

  it('picks neither mid-reply: each restarts the agent', async () => {
    const t = await local();
    t.f.componentInstance.busy.set(true);
    await t.settle();
    expect(t.pills().map((p) => p.disabled)).toEqual([true, true]);
  });

  it('asks for nothing when the pick is what the tab is on', async () => {
    const t = await local();
    t.pills()[1].click();
    await t.settle();
    t.options()[0].click();
    await t.settle();
    expect(api.acpSetConfig).not.toHaveBeenCalled();
    expect(t.pills()[1].classList).not.toContain('pending');
  });

  it('picks a mode for this tab', async () => {
    const t = await local();
    t.pills()[1].click();
    await t.settle();
    t.options()[1].click();
    await t.settle();
    expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'mode', 'full', false);
  });
});

@Component({
  imports: [ChatFooterComponent],
  template: `<hmx-chat-footer [agent]="agent()" [voiceKey]="'draft:1'" [held]="held()" [modes]="modes()" [config]="config()" (picked)="picks.push($event)" />`,
})
class PlanHost {
  agent = signal<AgentDto | null>(null);
  held = signal<{ model: string | null; effort: string | null } | null>({ model: 'claude-opus-5-5', effort: 'high' });
  modes = signal(false);
  config = signal<AcpConfigOption[]>([]);
  picks: { category: string; value: string }[] = [];
}

describe('ChatFooterComponent for a planner', () => {
  afterEach(() => setClaudeModels([]));

  async function plan(set: (h: PlanHost) => void = () => {}) {
    setClaudeModels([{ value: 'claude-opus-5-5', name: 'Opus 5.5' }, { value: 'haiku', name: 'Haiku' }] as Parameters<typeof setClaudeModels>[0]);
    const f = TestBed.createComponent(PlanHost);
    set(f.componentInstance);
    f.detectChanges();
    await f.whenStable();
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const footer = f.debugElement.query(By.directive(ChatFooterComponent)).componentInstance as ChatFooterComponent;
    const pickers = () => [...el.querySelectorAll<HTMLElement>('hmx-option-picker')];
    return { f, el, host: f.componentInstance, footer, pickers };
  }

  it('with no agent yet, names what it will start with, and says what was picked', async () => {
    const { f, el, host, footer, pickers } = await plan();
    expect(pickers().length).toBe(2);
    expect(pickers()[0].textContent).toContain('Opus 5.5');
    expect(pickers()[1].textContent).toContain('High');
    expect(el.querySelector('.ctx')).toBeNull();
    expect(el.querySelector('hmx-voice-pill')).not.toBeNull();
    footer.open('model');
    f.detectChanges();
    [...el.querySelectorAll<HTMLElement>('[role=option]')].find((o) => o.textContent!.includes('Haiku'))!.click();
    expect(host.picks).toEqual([{ category: 'model', value: 'haiku' }]);
    footer.cycle('thought_level');
    expect(host.picks[1].category).toBe('thought_level');
    expect(api.acpSetStartPick).not.toHaveBeenCalled();
    expect(api.acpSetConfig).not.toHaveBeenCalled();
    host.held.set({ model: 'haiku', effort: null });
    f.detectChanges();
    expect(pickers()[0].textContent).toContain('Haiku');
  });

  it('without modes there is no Mode, by key or by name', async () => {
    const { footer, pickers, f } = await plan((h) => {
      h.agent.set({ id: 'a1', name: 'Plan', status: 'idle', kind: 'acp' });
      h.held.set(null);
      h.config.set(CFG);
    });
    expect(pickers().length).toBe(2);
    footer.cycle('mode');
    footer.open('mode');
    f.detectChanges();
    expect(api.acpSetConfig).not.toHaveBeenCalled();
    expect(f.nativeElement.querySelector('[role=listbox]')).toBeNull();
  });
});
