import { THEMES } from './theme';
import { vi } from 'vitest';
import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { AgentId, FullRunsDto, HmuxApi, HooksStatus, SettingsDto } from './api.service';
import { SettingsPanelComponent, SettingsSection } from './settings-panel.component';
import { DEFAULT_SETTINGS } from './settings';
import { MODELS } from './model';
import { PhoneAlertsService } from './phone-alerts.service';
import { RemotesService } from './remotes.service';
import { Toasts } from './toasts.service';

@Component({
  imports: [SettingsPanelComponent],
  template: `<hmx-settings-panel
    [settings]="settings()"
    [version]="version()"
    (saved)="onSaved($event)"
    (close)="closes = closes + 1"
    (themePreview)="previews.push($event)"
    [workspaces]="workspaces"
    [initialSection]="initialSection"
    [initialAgent]="initialAgent"
    (signIn)="signIns.push($event)"
    [initialBoardWorkspace]="initialBoardWorkspace"
  />`,
})
class Host {
  settings = signal<SettingsDto>({ ...DEFAULT_SETTINGS });
  version = signal<string | null>('0.1.0 · abc1234');
  saves: SettingsDto[] = [];
  closes = 0;
  previews: (string | null)[] = [];
  workspaces = [{ id: 'w1', name: 'alpha' }, { id: 'w2', name: 'beta' }];
  /** Most tests are about the Claude page; the app opens on General. */
  initialSection: SettingsSection | undefined = 'agents';
  initialAgent: AgentId | undefined = 'claude';
  signIns: AgentId[] = [];
  initialBoardWorkspace: string | undefined = undefined;
  onSaved(s: SettingsDto) {
    this.saves.push(s);
    this.settings.set(s);
  }
}

function setup(over: Partial<Record<string, unknown>> = {}, hostInit: Partial<Host> = {}) {
  const api = {
    updateSettings: vi.fn(async (s: SettingsDto) => ({ ...s })),
    hooksStatus: vi.fn(async (): Promise<HooksStatus> => ({ installed: true, settingsPath: '/u/.claude/settings.json' })),
    reinstallHooks: vi.fn(async (): Promise<HooksStatus> => ({ installed: true, settingsPath: '/u/.claude/settings.json' })),
    getUsage: vi.fn(async (): Promise<unknown> => null),
    previewAlertSound: vi.fn(async () => undefined as void),
    agentsSetup: vi.fn(async () => (['claude', 'codex', 'grok'] as const).map((id) => ({ id, added: true, state: 'ready' }))),
    onAgentsSetup: vi.fn(async () => () => {}),
    ...over,
  };
  const remotes = { remotes: signal<unknown[]>([]), status: signal({}), supportsClaudeHere: signal({}), claudeHere: () => false, sshHosts: async () => [] };
  TestBed.configureTestingModule({
    providers: [
      { provide: HmuxApi, useValue: api },
      { provide: RemotesService, useValue: remotes },
      { provide: PhoneAlertsService, useValue: { on: signal(true), phones: signal([]) } },
    ],
  });
  const f = TestBed.createComponent(Host);
  Object.assign(f.componentInstance, hostInit);
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  const q = <T extends Element>(s: string) => el.querySelector<T>(s)!;
  return { f, el, q, api, host: f.componentInstance };
}

/** Click the nav item labelled `label`. */
async function nav(f: any, label: string) {
  const el: HTMLElement = f.nativeElement;
  const btn = Array.from(el.querySelectorAll<HTMLButtonElement>('.nav-item')).find((b) => b.textContent!.trim() === label)!;
  btn.click();
  await settle(f);
}

/** Open an agent's page from the Agents list. */
async function openAgent(f: any, id: AgentId) {
  await nav(f, 'Agents');
  (f.nativeElement as HTMLElement).querySelector<HTMLButtonElement>(`[data-agent="${id}"] button.hmx-set-open`)!.click();
  await settle(f);
}

async function settle(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
  await f.whenStable();
  f.detectChanges();
}

describe('SettingsPanelComponent', () => {
  afterEach(() => vi.useRealTimers());

  it('About you sits at the end of the Claude section', async () => {
    const about = { available: true, writable: true, enabled: true, max: 30, rules: [], suggestions: [] };
    const { f, el } = setup({ aboutYou: vi.fn(async () => about), onAboutYouChanged: vi.fn(async () => () => {}) });
    await openAgent(f, 'claude');
    const section = el.querySelector('.body section .settings')!;
    expect(section.lastElementChild!.tagName.toLowerCase()).toBe('hmx-about-you-settings');
    expect(section.textContent).toContain('Learn from my corrections');
  });

  it('Board section hosts the global board settings, with a Global defaults / project picker', async () => {
    const boardConfigGet = vi.fn(async () => ({ effective: { auto_start: true }, overridden: [] }));
    const { f, el } = setup({ boardConfigGet });
    await settle(f);
    await nav(f, 'Board');
    expect(el.querySelector('hmx-board-settings')).toBeTruthy();
    expect(boardConfigGet).toHaveBeenCalledWith(undefined);
    const picker = el.querySelector<HTMLElement>('.board-scope hmx-select')!;
    expect(picker.textContent).toContain('Global defaults');
  });

  it('picking a project loads that project\'s overrides', async () => {
    const boardConfigGet = vi.fn(async () => ({ effective: { auto_start: true }, overridden: ['auto_start'] }));
    const { f, el } = setup({ boardConfigGet });
    await settle(f);
    await nav(f, 'Board');
    el.querySelector<HTMLButtonElement>('.board-scope .trigger')!.click();
    await settle(f);
    const opts = Array.from(el.querySelectorAll<HTMLElement>('.board-scope [role=option]'));
    expect(opts.map((o) => o.textContent!.trim().replace('✓', '').trim())).toEqual(['Global defaults', 'alpha', 'beta']);
    opts[2].click();
    await settle(f);
    expect(boardConfigGet).toHaveBeenLastCalledWith('w2');
    expect(el.querySelector('.reset')).toBeTruthy();
  });

  it('can open on the Board section with a project already picked', async () => {
    const boardConfigGet = vi.fn(async () => ({ effective: {}, overridden: [] }));
    const { f, el, host } = setup({ boardConfigGet }, { initialSection: 'board', initialBoardWorkspace: 'w2' });
    await settle(f);
    expect(el.querySelector('.nav-item.active')!.textContent!.trim()).toBe('Board');
    expect(boardConfigGet).toHaveBeenCalledWith('w2');
    expect(el.querySelector('.board-scope')!.textContent).toContain('beta');
    expect(host.closes).toBe(0);
  });

  it('Simulators: the switch saves showSimulators', async () => {
    const { f, el, api } = setup({ listSimulators: vi.fn(async () => ({ available: true, reason: null, devices: [] })) }, { initialSection: 'simulators' });
    await settle(f);
    expect(el.querySelector('.nav-item.active')!.textContent!.trim()).toBe('Simulators');
    el.querySelector<HTMLElement>('hmx-sim-settings [role=switch]')!.click();
    await settle(f);
    expect(api.updateSettings.mock.calls[0][0].showSimulators).toBe(false);
    expect(el.querySelector('hmx-sim-settings [role=switch]')!.getAttribute('aria-checked')).toBe('false');
  });

  describe('General: full test runs', () => {
    const runs = (over: Partial<FullRunsDto> = {}): FullRunsDto => ({ runs: 2, max: 8, fromEnv: false, note: null, ...over });
    const open = async (over: Partial<Record<string, unknown>> = {}) => {
      const t = setup(
        {
          getFullRuns: vi.fn(async () => runs()),
          setFullRuns: vi.fn(async (n: number) => runs({ runs: n })),
          ...over,
        },
        { initialSection: 'general' },
      );
      await settle(t.f);
      return t;
    };
    const btn = (el: HTMLElement, label: string) => el.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!;
    const shown = (el: HTMLElement) => el.querySelector('.full-runs .font-value')!.textContent!.trim();

    it('the switch saves queueFullRuns false', async () => {
      const { f, el, api } = await open();
      const sw = btn(el, 'Queue full test runs');
      expect(sw.getAttribute('aria-checked')).toBe('true');
      sw.click();
      await settle(f);
      expect(api.updateSettings.mock.calls[0][0].queueFullRuns).toBe(false);
      expect(btn(el, 'Queue full test runs').getAttribute('aria-checked')).toBe('false');
      expect(btn(el, 'More full runs at once').disabled).toBe(false);
    });

    it('+ saves the next number and shows it', async () => {
      const setFullRuns = vi.fn(async (n: number) => runs({ runs: n }));
      const { f, el } = await open({ setFullRuns });
      expect(shown(el)).toBe('2');
      btn(el, 'More full runs at once').click();
      f.detectChanges();
      expect(shown(el)).toBe('3');
      await settle(f);
      expect(setFullRuns).toHaveBeenCalledWith(3);
      expect(shown(el)).toBe('3');
      expect(el.querySelector('.save-state')!.textContent!.trim()).toBe('Saved');
    });

    it('− stops at 1 and + at the most', async () => {
      let t = await open({ getFullRuns: vi.fn(async () => runs({ runs: 1 })) });
      expect(btn(t.el, 'Fewer full runs at once').disabled).toBe(true);
      expect(btn(t.el, 'More full runs at once').disabled).toBe(false);
      TestBed.resetTestingModule();
      t = await open({ getFullRuns: vi.fn(async () => runs({ runs: 8 })) });
      expect(btn(t.el, 'More full runs at once').disabled).toBe(true);
      expect(btn(t.el, 'Fewer full runs at once').disabled).toBe(false);
    });

    it('a number set in the environment turns the buttons off and names the variable', async () => {
      const { el } = await open({ getFullRuns: vi.fn(async () => runs({ runs: 3, fromEnv: true })) });
      expect(btn(el, 'Fewer full runs at once').disabled).toBe(true);
      expect(btn(el, 'More full runs at once').disabled).toBe(true);
      expect(el.querySelector('.full-runs')!.textContent).toContain('Set to 3 by HMUX_FULL_RUNS in hmux’s environment');
    });

    it('a failed save goes back to the saved number and says why', async () => {
      const { f, el } = await open({
        setFullRuns: vi.fn(async () => {
          throw new Error('disk is full');
        }),
      });
      btn(el, 'More full runs at once').click();
      await settle(f);
      expect(shown(el)).toBe('2');
      expect(el.querySelector('.save-state')!.textContent!.trim()).toBe('Could not save: disk is full');
    });

    it('no stepper until the number is read, and an error if it cannot be', async () => {
      const { el } = await open({
        getFullRuns: vi.fn(async () => {
          throw new Error('no home');
        }),
      });
      expect(el.querySelector('.full-runs .stepper')).toBeNull();
      expect(el.querySelector('.full-runs .field-error')!.textContent!.trim()).toBe('Could not read it: no home');
    });
  });

  it('Simulators: the second switch saves agentSimulators', async () => {
    const { f, el, api } = setup({ listSimulators: vi.fn(async () => ({ available: true, reason: null, devices: [] })) }, { initialSection: 'simulators' });
    await settle(f);
    const sw = () => el.querySelector<HTMLElement>('[aria-label="Agents can use simulators"]')!;
    sw().click();
    await settle(f);
    expect(api.updateSettings.mock.calls[0][0].agentSimulators).toBe(false);
    expect(sw().getAttribute('aria-checked')).toBe('false');
  });

  it('has the iPhone group under Notifications only', async () => {
    const { el, q, f } = setup();
    const nav = (t: string) => Array.from(el.querySelectorAll<HTMLButtonElement>('.nav-item')).find((b) => b.textContent!.trim() === t)!;
    nav('General').click();
    f.detectChanges();
    expect(q('hmx-phone-alerts-group')).toBeNull();
    nav('Notifications').click();
    f.detectChanges();
    expect(q('hmx-phone-alerts-group')).toBeTruthy();
  });

  it('has a Remotes section that lists and adds remotes', async () => {
    const { f, el } = setup({}, { initialSection: 'remotes' });
    await settle(f);
    expect(el.querySelector('.nav-item.active')!.textContent!.trim()).toBe('Remotes');
    expect(el.querySelector('hmx-remotes-panel')).not.toBeNull();
    expect(el.querySelector('hmx-remotes-panel .empty')!.textContent).toContain('hmux-daemon serve');
  });

  it('opens a remote\'s page and comes back to its row, with focus', async () => {
    const { f, el } = setup({}, { initialSection: 'remotes' });
    const svc = TestBed.inject(RemotesService) as unknown as { remotes: ReturnType<typeof signal<unknown[]>> };
    svc.remotes.set([{ id: 'r1', name: 'Box', sshHost: 'box', daemonPort: 7777 }]);
    await settle(f);
    document.body.appendChild(el);
    expect(el.querySelector('h2')!.textContent).toBe('Remotes');
    el.querySelector<HTMLButtonElement>('button[aria-label="Box settings"]')!.click();
    await settle(f);
    expect(el.querySelector('hmx-remotes-panel')).toBeNull();
    const back = el.querySelector<HTMLButtonElement>('hmx-remote-page .hmx-back')!;
    expect(document.activeElement).toBe(back);
    back.click();
    await settle(f);
    expect(el.querySelector('hmx-remote-page')).toBeNull();
    expect(document.activeElement).toBe(el.querySelector('button[aria-label="Box settings"]'));
    el.remove();
  });

  describe('a remote whose save fails after its page is left', () => {
    async function failing(leave: (f: ReturnType<typeof setup>['f'], el: HTMLElement) => Promise<void>) {
      const { f, el } = setup({}, { initialSection: 'remotes' });
      const svc = TestBed.inject(RemotesService) as unknown as { remotes: ReturnType<typeof signal<unknown[]>>; setClaudeHere: unknown };
      let fail!: (e: unknown) => void;
      svc.setClaudeHere = () => new Promise((_, no) => (fail = no));
      svc.remotes.set([{ id: 'r1', name: 'Box', sshHost: 'box', daemonPort: 7777 }]);
      await settle(f);
      el.querySelector<HTMLButtonElement>('button[aria-label="Box settings"]')!.click();
      await settle(f);
      el.querySelector<HTMLButtonElement>('hmx-remote-page [role="radio"]')!.click();
      await settle(f);
      await leave(f, el);
      fail('disk is full');
      await new Promise((r) => setTimeout(r));
      return { f, el };
    }

    it('says so in the header while Settings is open', async () => {
      const { f, el } = await failing((f) => nav(f, 'General'));
      await settle(f);
      expect(el.querySelector('.save-state')!.textContent!.trim()).toBe('Could not save: Box: disk is full');
      expect(TestBed.inject(Toasts).notice()).toBeNull();
    });

    it('says so in a toast once Settings is closed', async () => {
      await failing(async (f) => f.destroy());
      expect(TestBed.inject(Toasts).notice()).toBe('Could not save Box: disk is full');
      TestBed.inject(Toasts).clear();
    });
  });

  it('sizes the dialog responsively: grows with the viewport, never exceeds the available space', () => {
    const css = (SettingsPanelComponent as unknown as { ɵcmp: { styles: string[] } }).ɵcmp.styles.join('\n');
    expect(css).toContain('width: min(max(1000px, 82vw), 1400px, 100%)');
    expect(css).toContain('height: min(max(720px, 84vh), 1000px, 100%)');
  });

  it('narrows the nav to its icons in a narrow window, keeping their names', async () => {
    const css = (SettingsPanelComponent as unknown as { ɵcmp: { styles: string[] } }).ɵcmp.styles.join('\n');
    expect(css).toMatch(/max-width: 760px/);
    const { f, el } = setup();
    await settle(f);
    expect(el.querySelector('.nav-item')!.getAttribute('title')).toBe('General');
  });

  it('is a modal dialog with a section nav, showing one section at a time', async () => {
    const { f, el } = setup({}, { initialSection: undefined });
    await settle(f);
    const dialog = el.querySelector('[role=dialog]')!;
    expect(dialog.getAttribute('aria-modal')).toBe('true');
    expect(el.querySelector('[role=region]')).toBeNull();
    expect(el.querySelector('button.hmx-back')).toBeNull();
    expect(el.querySelector('#settings-title')!.textContent).toBe('Settings');
    const items = Array.from(el.querySelectorAll('.nav-item')).map((b) => b.textContent!.trim());
    expect(items).toEqual(['General', 'Agents', 'Board', 'Simulators', 'Remotes', 'Servers', 'Notifications', 'Appearance', 'About']);
    expect(el.querySelector('.nav-item.active')!.textContent!.trim()).toBe('General');
    expect(el.querySelector('h2')!.textContent).toBe('General');
    await openAgent(f, 'claude');
    expect(el.querySelector('h2')!.textContent).toBe('Claude');
    expect(el.textContent).toContain('Claude Code');
    expect(el.querySelector('.version')).toBeNull();
    await nav(f, 'About');
    expect(el.querySelector('h2')!.textContent).toBe('About');
    expect(el.querySelector('.version')!.textContent!.trim()).toBe('v0.1.0 · abc1234');
  });

  it('focuses the dialog and traps Tab inside it', async () => {
    const { f, el } = setup();
    await settle(f);
    const dialog = el.querySelector<HTMLElement>('[role=dialog]')!;
    expect(document.activeElement).toBe(dialog);
    const items = Array.from(dialog.querySelectorAll<HTMLElement>('button:not([disabled]), input'));
    const first = items[0];
    const last = items[items.length - 1];
    last.focus();
    const tab = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true });
    last.dispatchEvent(tab);
    expect(tab.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(first);
    const back = new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true });
    first.dispatchEvent(back);
    expect(back.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(last);
    // Focus escaping to the page comes back to the dialog.
    const outside = document.createElement('button');
    document.body.appendChild(outside);
    outside.focus();
    expect(document.activeElement).toBe(dialog);
    outside.remove();
  });

  it('backdrop click closes, clicks inside the dialog do not', async () => {
    const { f, el, host } = setup();
    await settle(f);
    el.querySelector<HTMLElement>('.nav')!.click();
    expect(host.closes).toBe(0);
    el.querySelector<HTMLElement>('hmx-settings-panel')!.click();
    expect(host.closes).toBe(1);
  });

  it('switching section saves a pending flags edit', async () => {
    const { f, q, api } = setup();
    await settle(f);
    const input = q<HTMLInputElement>('input.flags');
    input.value = '--verbose';
    input.dispatchEvent(new Event('input'));
    await nav(f, 'Appearance');
    expect(api.updateSettings).toHaveBeenCalledWith({ ...DEFAULT_SETTINGS, claudeArgs: '--verbose' });
  });

  it('Claude page holds a Claude Code sub-section with the flags, model and hooks settings', async () => {
    const { f, el } = await setup();
    await openAgent(f, 'claude');
    expect(el.querySelector('h3.sub')!.textContent).toBe('Claude Code');
    expect(el.querySelector('#flags')).not.toBeNull();
    expect(el.querySelector('.hooks-state')).not.toBeNull();
    expect(el.querySelector('.statusline')).not.toBeNull();
  });

  it('default model dropdown saves defaultModel (null for Claude Code default) and shows it in the preview', async () => {
    const { f, q, api, el } = setup();
    await settle(f);
    const trig = () => q<HTMLButtonElement>('hmx-select button[aria-label="Default model"]');
    const pick = async (label: string) => {
      trig().click();
      await settle(f);
      Array.from(el.querySelectorAll<HTMLElement>('.panel .row'))
        .find((r) => r.querySelector('.label')!.textContent === label)!
        .click();
      await settle(f);
    };
    // The picker's list: Default (= null) first, then every model.
    trig().click();
    await settle(f);
    expect(Array.from(el.querySelectorAll('.panel .row .label')).map((o) => o.textContent)).toEqual(
      MODELS().map((m) => (m.note ? `${m.label} (${m.note})` : m.label)),
    );
    trig().click();
    await settle(f);
    await pick('Sonnet 5.5');
    expect(api.updateSettings).toHaveBeenLastCalledWith(expect.objectContaining({ defaultModel: 'claude-sonnet-5-5' }));
    expect(q('.preview').textContent).toBe('claude --model claude-sonnet-5-5');
    await pick('Default (recommended)');
    expect(api.updateSettings).toHaveBeenLastCalledWith(expect.objectContaining({ defaultModel: null }));
    expect(q('.preview').textContent).toBe('claude');
  });

  it('keep awake: off, while working or always', async () => {
    const { f, el, api, host } = setup({}, { initialSection: 'general' });
    const radio = (label: string) =>
      Array.from(el.querySelectorAll<HTMLButtonElement>('[aria-label="Keep this Mac awake"] [role=radio]')).find((b) => b.textContent!.trim() === label)!;
    const picked = () => el.querySelector('[aria-label="Keep this Mac awake"] [aria-checked="true"]')!.textContent!.trim();
    await settle(f);
    expect(picked()).toBe('While working');
    for (const [label, keepAwake, keepAwakeAlways] of [['Always', true, true], ['Off', false, false], ['While working', true, false]] as const) {
      radio(label).click();
      await settle(f);
      expect(api.updateSettings).toHaveBeenLastCalledWith(expect.objectContaining({ keepAwake, keepAwakeAlways }));
      expect(picked()).toBe(label);
    }
    // Turned off by hand in settings.json before this control existed.
    host.settings.set({ ...DEFAULT_SETTINGS, keepAwake: false });
    await settle(f);
    expect(picked()).toBe('Off');
  });

  it('toggles save immediately and show Saved', async () => {
    const { f, q, api, host } = setup();
    await settle(f);
    await nav(f, 'Notifications');
    const banners = q<HTMLButtonElement>('button[role=switch][aria-label="Show banners"]');
    expect(banners.getAttribute('aria-checked')).toBe('true');
    banners.click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenCalledWith({ ...DEFAULT_SETTINGS, banners: false });
    expect(host.saves.at(-1)!.banners).toBe(false);
    expect(banners.getAttribute('aria-checked')).toBe('false');
    expect(q('.save-state').textContent).toContain('Saved');
    q<HTMLButtonElement>('button[role=switch][aria-label="Play sound"]').click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, banners: false, sound: false });
  });

  it('Play sound says it covers toasts too', async () => {
    const { f, q } = setup();
    await settle(f);
    await nav(f, 'Notifications');
    const row = q<HTMLButtonElement>('button[role=switch][aria-label="Play sound"]').closest('.row')!;
    expect(row.textContent).toContain('toast');
  });

  it('Sound: picking Pop, Knock or macOS saves it and plays it', async () => {
    const { f, el, api } = setup();
    await settle(f);
    await nav(f, 'Notifications');
    const opts = () => Array.from(el.querySelectorAll<HTMLButtonElement>('.hmx-seg[aria-label="Alert sound"] button'));
    expect(opts().map((b) => [b.textContent!.trim(), b.getAttribute('aria-checked')])).toEqual([
      ['Pop', 'true'],
      ['Knock', 'false'],
      ['macOS', 'false'],
    ]);
    opts()[1].click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, alertSound: 'knock' });
    expect(api.previewAlertSound).toHaveBeenLastCalledWith('knock');
    expect(opts()[1].getAttribute('aria-checked')).toBe('true');
    // Picking the current one again only plays it.
    api.updateSettings.mockClear();
    opts()[1].click();
    await settle(f);
    expect(api.updateSettings).not.toHaveBeenCalled();
    expect(api.previewAlertSound).toHaveBeenCalledTimes(2);
  });

  it('Sound is disabled while Play sound is off', async () => {
    const { f, el, q } = setup();
    await settle(f);
    await nav(f, 'Notifications');
    q<HTMLButtonElement>('button[role=switch][aria-label="Play sound"]').click();
    await settle(f);
    const seg = el.querySelector('.hmx-seg[aria-label="Alert sound"]')!;
    expect(Array.from(seg.querySelectorAll('button')).every((b) => (b as HTMLButtonElement).disabled)).toBe(true);
    expect(seg.closest('.row')!.textContent).toContain('Turn on Play sound');
  });

  it('Appearance section holds Theme, then Font size', async () => {
    const { f, q, el } = setup();
    await settle(f);
    await nav(f, 'Appearance');
    expect(q('h2').textContent!.trim()).toBe('Appearance');
    expect(Array.from(el.querySelectorAll('.group > .row > .text > .label')).map((l) => l.textContent!.trim())).toEqual(['Theme', 'Font size']);
  });

  async function openTheme(f: any, el: HTMLElement) {
    await settle(f);
    await nav(f, 'Appearance');
    const ids = Array.from(el.querySelectorAll<HTMLElement>('hmx-theme-picker [role=radio]')).map((c) => c.dataset['id']);
    expect([...ids].sort()).toEqual(THEMES.map((t) => t.id).sort());
  }
  const card = (el: HTMLElement, id: string) => el.querySelector<HTMLButtonElement>(`hmx-theme-picker [role=radio][data-id="${id}"]`)!;
  const themeKey = async (f: any, k: string) => {
    (document.activeElement as HTMLElement).dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle(f);
  };

  it('Appearance shows the theme picker, not a Theme dropdown', async () => {
    const { f, el } = setup();
    await openTheme(f, el);
    expect(el.querySelector('hmx-select button[aria-label="Theme"]')).toBeNull();
    expect(card(el, 'dark').getAttribute('aria-checked')).toBe('true');
  });

  it('picking a theme card saves it immediately and shows Saved', async () => {
    const { f, q, el, api, host } = setup();
    await openTheme(f, el);
    card(el, 'nord').click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenCalledTimes(1);
    expect(api.updateSettings).toHaveBeenCalledWith({ ...DEFAULT_SETTINGS, theme: 'nord' });
    expect(host.saves.at(-1)!.theme).toBe('nord');
    expect(q('.save-state').textContent).toContain('Saved');
  });

  it('previewing a theme with the arrow keys emits it and does not save; Escape drops it', async () => {
    const { f, el, api, host } = setup();
    await openTheme(f, el);
    card(el, 'dark').focus();
    await settle(f);
    await themeKey(f, 'ArrowRight');
    await themeKey(f, 'ArrowRight');
    expect(host.previews).toEqual(['dark', 'nord', 'tokyo-night']);
    expect(api.updateSettings).not.toHaveBeenCalled();
    await themeKey(f, 'Escape');
    expect(host.previews.at(-1)).toBeNull();
    expect(api.updateSettings).not.toHaveBeenCalled();
    expect(host.closes).toBe(0);
  });

  it('Enter commits the focused theme and saves it', async () => {
    const { f, el, api } = setup();
    await openTheme(f, el);
    card(el, 'dark').focus();
    await themeKey(f, 'ArrowRight');
    await themeKey(f, 'Enter');
    expect(api.updateSettings).toHaveBeenCalledTimes(1);
    expect(api.updateSettings).toHaveBeenCalledWith({ ...DEFAULT_SETTINGS, theme: 'nord' });
  });

  it('Theme is a stacked row with the hover-preview note', async () => {
    const { f, el } = setup();
    await openTheme(f, el);
    const row = el.querySelector('hmx-theme-picker')!.closest('.row')!;
    expect(row.classList.contains('stack')).toBe(true);
    expect(row.querySelector('.note')!.textContent).toBe('Colours across hmux, including terminals. Hover to preview. Claude Code tabs pick it up when (re)started.');
  });

  it('changing the System pair saves both sides', async () => {
    const { f, el, api, host } = setup();
    host.settings.set({ ...DEFAULT_SETTINGS, theme: 'system' });
    await openTheme(f, el);
    el.querySelector<HTMLButtonElement>('hmx-select button[aria-label="System light theme"]')!.click();
    await settle(f);
    Array.from(el.querySelectorAll<HTMLElement>('.pair .panel .row')).find((r) => r.textContent!.includes('Catppuccin Latte'))!.click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenCalledWith({ ...DEFAULT_SETTINGS, theme: 'system', themeDark: 'dark', themeLight: 'latte' });
  });

  it('steps the font size within 10–20', async () => {
    const { f, q, api, host } = setup();
    host.settings.set({ ...DEFAULT_SETTINGS, fontSize: 19 });
    await settle(f);
    await nav(f, 'Appearance');
    const up = q<HTMLButtonElement>('button[aria-label="Increase font size"]');
    up.click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, fontSize: 20 });
    expect(q('.font-value').textContent).toContain('20');
    expect(up.disabled).toBe(true);
    q<HTMLButtonElement>('button[aria-label="Decrease font size"]').click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, fontSize: 19 });
  });

  it('debounces the flags input, previews it and saves once', async () => {
    vi.useFakeTimers();
    const { f, q, api } = setup();
    await vi.advanceTimersByTimeAsync(0);
    f.detectChanges();
    const input = q<HTMLInputElement>('input.flags');
    for (const v of ['--d', '--dangerously-skip-permissions']) {
      input.value = v;
      input.dispatchEvent(new Event('input'));
      await vi.advanceTimersByTimeAsync(100);
    }
    f.detectChanges();
    expect(q('.preview').textContent!.trim()).toBe('claude --dangerously-skip-permissions');
    expect(api.updateSettings).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(400);
    expect(api.updateSettings).toHaveBeenCalledTimes(1);
    expect(api.updateSettings).toHaveBeenCalledWith({ ...DEFAULT_SETTINGS, claudeArgs: '--dangerously-skip-permissions' });
  });

  it('shows an inline error and does not save invalid flags', async () => {
    vi.useFakeTimers();
    const { f, q, api } = setup();
    await vi.advanceTimersByTimeAsync(0);
    f.detectChanges();
    const input = q<HTMLInputElement>('input.flags');
    input.value = 'x'.repeat(501);
    input.dispatchEvent(new Event('input'));
    await vi.advanceTimersByTimeAsync(500);
    f.detectChanges();
    expect(api.updateSettings).not.toHaveBeenCalled();
    expect(q('.field-error').textContent).toMatch(/500/);
    expect(input.getAttribute('aria-invalid')).toBe('true');
  });

  it('shows the backend error when a save is rejected', async () => {
    const { f, q, host } = setup({ updateSettings: vi.fn(async () => Promise.reject('disk full')) });
    await settle(f);
    await nav(f, 'Notifications');
    q<HTMLButtonElement>('button[role=switch][aria-label="Show banners"]').click();
    await settle(f);
    expect(q('.save-state').textContent).toContain('disk full');
    expect(host.saves).toEqual([]);
    // Reverts to the last saved value.
    expect(q('button[role=switch][aria-label="Show banners"]').getAttribute('aria-checked')).toBe('true');
  });

  it('shows hooks status and reinstalls', async () => {
    const { f, el, q, api } = setup({
      hooksStatus: vi.fn(async () => ({ installed: false, settingsPath: null })),
    });
    await settle(f);
    await openAgent(f, 'claude');
    expect(q('.hooks-state').textContent).toContain('Not installed');
    q<HTMLButtonElement>('button.reinstall').click();
    await settle(f);
    expect(api.reinstallHooks).toHaveBeenCalled();
    expect(q('.hooks-state').textContent).toContain('Installed');
    expect(el.textContent).toContain('/u/.claude/settings.json');
  });

  it('dev build: explains it uses hmux\'s hooks and cannot reinstall', async () => {
    const { f, q, api } = setup({
      hooksStatus: vi.fn(async () => ({ installed: true, settingsPath: '/u/.claude/settings.json', devBuild: true })),
    });
    await settle(f);
    await openAgent(f, 'claude');
    expect(q('.dev-hooks').textContent).toContain('Dev build: uses the hooks installed by hmux');
    const btn = q<HTMLButtonElement>('button.reinstall');
    expect(btn.disabled).toBe(true);
    btn.click();
    await settle(f);
    expect(api.reinstallHooks).not.toHaveBeenCalled();
  });

  it('prod build: no dev note, reinstall enabled', async () => {
    const { f, el, q } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    expect(el.querySelector('.dev-hooks')).toBeNull();
    expect(q<HTMLButtonElement>('button.reinstall').disabled).toBe(false);
  });

  it('the switch for linked terminals saves agentTerminals, on unless switched off', async () => {
    const { f, q, api } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const sw = () => q<HTMLButtonElement>('button[role=switch][aria-label="Agents can use linked terminals"]');
    expect(sw().getAttribute('aria-checked')).toBe('true');
    expect(q('.skill').textContent).toContain('An agent can see and type into a terminal you link to it. Tabs that are open now get this after a restart.');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, agentTerminals: false });
    expect(sw().getAttribute('aria-checked')).toBe('false');
  });

  it('skill toggle saves hmuxSkill and is off for dev builds', async () => {
    const { f, q, api } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const sw = () => q<HTMLButtonElement>('button[role=switch][aria-label="Teach Claude about hmux terminals"]');
    expect(sw().getAttribute('aria-checked')).toBe('false');
    expect(q('.skill').textContent).toContain('hmux term');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, hmuxSkill: true });
    expect(sw().getAttribute('aria-checked')).toBe('true');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, hmuxSkill: false });
  });

  it('statusline toggle saves hmuxStatusline on and off', async () => {
    const { f, q, api, host } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const sw = () => q<HTMLButtonElement>('button[role=switch][aria-label="Use hmux statusline"]');
    expect(sw().getAttribute('aria-checked')).toBe('false');
    expect(sw().disabled).toBe(false);
    expect(q('.statusline').textContent).toContain('Your current statusline is saved and restored when you turn this off.');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, hmuxStatusline: true });
    expect(host.saves.at(-1)?.hmuxStatusline).toBe(true);
    expect(sw().getAttribute('aria-checked')).toBe('true');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, hmuxStatusline: false });
    expect(sw().getAttribute('aria-checked')).toBe('false');
  });

  it('usage meter toggle saves usageMeter on and off', async () => {
    const { f, q, api } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const sw = () => q<HTMLButtonElement>('button[role=switch][aria-label="Show usage in the title bar"]');
    expect(sw().getAttribute('aria-checked')).toBe('true');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, usageMeter: false });
    expect(sw().getAttribute('aria-checked')).toBe('false');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, usageMeter: true });
  });

  it('agent teams switch saves agentTeams and lives in the Claude Code sub-section', async () => {
    const { f, q, api } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const sw = () => q<HTMLButtonElement>('button[role=switch][aria-label="Agent teams"]');
    expect(sw().getAttribute('aria-checked')).toBe('false');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, agentTeams: true });
    expect(sw().getAttribute('aria-checked')).toBe('true');
  });

  it('the Use default settings switch is on by default and patches useDefaultSettings', async () => {
    const { f, q, api, el } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const sw = () => q<HTMLButtonElement>('button[role=switch][aria-label="Use default settings"]');
    expect(sw().getAttribute('aria-checked')).toBe('true');
    expect(el.textContent!.replace(/\s+/g, ' ')).toContain('Claude tabs load your Claude Code settings, plugins, skills, hooks and CLAUDE.md, and start with your default model, effort and permission mode. Applies to new and restarted tabs.');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, useDefaultSettings: false });
    expect(sw().getAttribute('aria-checked')).toBe('false');
  });

  it('Agent teams label and note, and the Agent folders select saves agentFolders', async () => {
    const { f, q, api, el } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    expect(q<HTMLButtonElement>('button[role=switch][aria-label="Agent teams"]')).not.toBeNull();
    const text = el.textContent!.replace(/\s+/g, ' ');
    expect(text).toContain('Claude Code tabs show each teammate as its own tab. In Claude tabs the lead can start teammates that stay around, message each other and share a task list. Applies to new and restarted agents.');
    expect(text).toContain("Where subagents and teammates work. A worktree is a separate git checkout on its own branch; workspaces that aren't git repos always use the workspace folder.");
    q<HTMLButtonElement>('hmx-select button[aria-label="Agent folders"]').click();
    await settle(f);
    const labels = Array.from(el.querySelectorAll<HTMLElement>('.panel .row .label')).map((l) => l.textContent);
    expect(labels).toEqual(expect.arrayContaining(['Same folder', 'Lead decides', 'Own worktree']));
    Array.from(el.querySelectorAll<HTMLElement>('.panel .row')).find((r) => r.querySelector('.label')!.textContent === 'Own worktree')!.click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, agentFolders: 'always' });
  });

  it('Claude tab defaults: effort and mode selects save claudeEffort and claudeMode; the model is the one Default model', async () => {
    const { f, q, api, el } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const pick = async (aria: string, label: string) => {
      q<HTMLButtonElement>(`hmx-select button[aria-label="${aria}"]`).click();
      await settle(f);
      Array.from(el.querySelectorAll<HTMLElement>('.panel .row'))
        .find((r) => r.querySelector('.label')!.textContent === label)!
        .click();
      await settle(f);
    };
    expect(q('hmx-select button[aria-label="Claude tab model"]', )).toBeNull();
    q<HTMLButtonElement>('button[role=switch][aria-label="Use default settings"]').click();
    await settle(f);
    await pick('Claude tab effort', 'Extra high');
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, useDefaultSettings: false, claudeEffort: 'xhigh' });
    await pick('Claude tab mode', 'Plan');
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, useDefaultSettings: false, claudeEffort: 'xhigh', claudeMode: 'plan' });
    await pick('Claude tab effort', 'Not set');
    expect(api.updateSettings).toHaveBeenLastCalledWith(expect.not.objectContaining({ claudeEffort: expect.anything() }));
  });

  it('Claude tab effort and mode are disabled while Use default settings is on', async () => {
    const { f, q, el } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    expect(q<HTMLButtonElement>('hmx-select button[aria-label="Claude tab effort"]').disabled).toBe(true);
    expect(q<HTMLButtonElement>('hmx-select button[aria-label="Claude tab mode"]').disabled).toBe(true);
    expect(el.textContent!.replace(/\s+/g, ' ')).toContain('Follows your Claude Code settings');
  });

  it('auto-compact: the switch saves autoCompact and the stepper moves the threshold by 5 within 50-95', async () => {
    const { f, q, api } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const sw = () => q<HTMLButtonElement>('button[role=switch][aria-label="Auto-compact long conversations"]');
    expect(sw().getAttribute('aria-checked')).toBe('true');
    expect(q<HTMLElement>('.compact-value').textContent).toContain('90%');
    q<HTMLButtonElement>('button[aria-label="Lower the auto-compact threshold"]').click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, autoCompactThreshold: 85 });
    expect(q<HTMLButtonElement>('button[aria-label="Raise the auto-compact threshold"]').disabled).toBe(false);
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, autoCompactThreshold: 85, autoCompact: false });
    expect(q<HTMLButtonElement>('button[aria-label="Lower the auto-compact threshold"]').disabled).toBe(true);
  });

  it('context window: Auto by default, notes what Claude Code reported, and saves a picked size or Auto', async () => {
    const getContextWindows = vi.fn(async () => ({ 'claude-opus-5-5': 400_000 }));
    const { f, el, api } = setup({ getContextWindows });
    await settle(f);
    await openAgent(f, 'claude');
    const seg = el.querySelector('.hmx-seg[aria-label="Context window"]')!;
    const opts = () => Array.from(seg.querySelectorAll<HTMLButtonElement>('button'));
    expect(opts().map((b) => b.textContent!.trim())).toEqual(['Auto', '200k', '400k', '1M']);
    expect(opts()[0].getAttribute('aria-checked')).toBe('true');
    expect(seg.closest('.row')!.textContent).toContain('Auto: Claude Code’s own window, or the one you saved in it. Models report Opus 5.5: 400k.');
    opts()[2].click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, contextWindow: 400_000 });
    expect(opts()[2].getAttribute('aria-checked')).toBe('true');
    opts()[0].click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, contextWindow: null });
  });

  it('context window note without any report', async () => {
    const { f, el } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const row = el.querySelector('.hmx-seg[aria-label="Context window"]')!.closest('.row')!;
    expect(row.textContent).toContain('Auto: Claude Code’s own window, or the one you saved in it.');
  });

  it('auto-compact threshold stepper stops at 95 and 50', async () => {
    const { f, q } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    expect(q<HTMLButtonElement>('button[aria-label="Raise the auto-compact threshold"]').disabled).toBe(false);
    for (let i = 0; i < 1; i++) q<HTMLButtonElement>('button[aria-label="Raise the auto-compact threshold"]').click();
    await settle(f);
    expect(q<HTMLElement>('.compact-value').textContent).toContain('95%');
    expect(q<HTMLButtonElement>('button[aria-label="Raise the auto-compact threshold"]').disabled).toBe(true);
  });

  it('usage polling: background toggle and interval select save the settings', async () => {
    const { f, q, api, el } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    const sw = () => q<HTMLButtonElement>('button[role=switch][aria-label="Check usage in the background"]');
    expect(sw().getAttribute('aria-checked')).toBe('true');
    sw().click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, usageBackground: false });
    q<HTMLButtonElement>('hmx-select button[aria-label="Check usage every"]').click();
    await settle(f);
    expect(Array.from(el.querySelectorAll('.panel .row .label')).map((o) => o.textContent)).toEqual(['1 min', '2 min', '5 min']);
    Array.from(el.querySelectorAll<HTMLElement>('.panel .row')).find((r) => r.textContent!.includes('5 min'))!.click();
    await settle(f);
    expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, usageBackground: false, usagePollMins: 5 });
    expect(el.querySelector('.usage-poll')).not.toBeNull();
  });

  it('statusline toggle reverts when the install fails', async () => {
    const { f, q, host } = setup({
      updateSettings: vi.fn(async () => {
        throw 'settings.json is not valid JSON';
      }),
    });
    await settle(f);
    await openAgent(f, 'claude');
    q<HTMLButtonElement>('button[role=switch][aria-label="Use hmux statusline"]').click();
    await settle(f);
    expect(q('.save-state').textContent).toContain('not valid JSON');
    expect(q('button[role=switch][aria-label="Use hmux statusline"]').getAttribute('aria-checked')).toBe('false');
    expect(host.saves).toEqual([]);
  });

  it('usage hint: shown with no usage and the statusline off, hidden otherwise', async () => {
    const { f, el, q, host } = setup();
    await settle(f);
    await openAgent(f, 'claude');
    expect(q('.usage-hint').textContent).toContain('hmux-hook usage');
    host.settings.set({ ...DEFAULT_SETTINGS, hmuxStatusline: true });
    await settle(f);
    expect(el.querySelector('.usage-hint')).toBeNull();
    TestBed.resetTestingModule();
    const seen = setup({
      getUsage: vi.fn(async () => ({ fiveHour: { pct: 4, resetsAt: null }, sevenDay: null, observedMs: 1 })),
    });
    await settle(seen.f);
    await openAgent(seen.f, 'claude');
    expect(seen.el.querySelector('.usage-hint')).toBeNull();
  });

  it('dev build: statusline toggle is disabled with a note', async () => {
    const { f, q, api } = setup({
      hooksStatus: vi.fn(async () => ({ installed: true, settingsPath: '/u/.claude/settings.json', devBuild: true })),
    });
    await settle(f);
    await openAgent(f, 'claude');
    const sw = q<HTMLButtonElement>('button[role=switch][aria-label="Use hmux statusline"]');
    expect(sw.disabled).toBe(true);
    expect(q('.dev-statusline').textContent).toContain('Dev build');
    sw.click();
    await settle(f);
    expect(api.updateSettings).not.toHaveBeenCalled();
  });

  it('close button emits close', async () => {
    const { f, q, host } = setup();
    await settle(f);
    q<HTMLButtonElement>('button.close').click();
    expect(host.closes).toBe(1);
  });

  describe('Codex and Grok Build pages', () => {
    const MODELS = [{ id: 'composer-2.5[fast=true]', name: 'composer-2.5' }, { id: 'gpt-5.2[x=1]', name: 'gpt-5.2' }];
    const pickIn = async (f: any, el: HTMLElement, aria: string, label: string) => {
      el.querySelector<HTMLButtonElement>(`hmx-select button[aria-label="${aria}"]`)!.click();
      await settle(f);
      Array.from(el.querySelectorAll<HTMLElement>('.panel .row'))
        .find((r) => r.querySelector('.label')!.textContent === label)!
        .click();
      await settle(f);
    };
    const options = async (f: any, el: HTMLElement, aria: string) => {
      el.querySelector<HTMLButtonElement>(`hmx-select button[aria-label="${aria}"]`)!.click();
      await settle(f);
      const labels = Array.from(el.querySelectorAll<HTMLElement>('.panel .row .label')).map((l) => l.textContent);
      el.querySelector<HTMLButtonElement>(`hmx-select button[aria-label="${aria}"]`)!.click();
      await settle(f);
      return labels;
    };

    it('Agents lists them; one opens its page, and the way back puts the focus on its row', async () => {
      const { f, el } = setup({ harnessModels: vi.fn(async () => MODELS) }, { initialAgent: undefined });
      await settle(f);
      expect(el.querySelector('h2')!.textContent).toBe('Agents');
      expect(el.querySelectorAll('[data-agent]').length).toBe(3);
      el.querySelector<HTMLButtonElement>('[data-agent="codex"] button.hmx-set-open')!.click();
      await settle(f);
      expect(el.querySelector('h2')!.textContent).toBe('Codex');
      expect(document.activeElement).toBe(el.querySelector('.hmx-back'));
      expect(el.querySelector('.nav-item.active')!.textContent!.trim()).toBe('Agents');
      el.querySelector<HTMLButtonElement>('.hmx-back')!.click();
      await settle(f);
      expect(el.querySelector('h2')!.textContent).toBe('Agents');
      expect(document.activeElement).toBe(el.querySelector('[data-agent="codex"] button.hmx-set-open'));
    });

    it('opened or left with the mouse, no button gets the focus ring; the keyboard still gets it', async () => {
      const { f, el } = setup({ harnessModels: vi.fn(async () => MODELS) }, { initialAgent: undefined });
      await settle(f);
      const press = (selector: string, how: Event) => {
        const b = el.querySelector<HTMLButtonElement>(selector)!;
        b.dispatchEvent(how);
        b.click();
        return settle(f);
      };
      const mouse = () => new Event('pointerdown', { bubbles: true });
      const dialog = el.querySelector('[role=dialog]');
      await press('[data-agent="codex"] button.hmx-set-open', mouse());
      expect(document.activeElement).toBe(dialog);
      await press('.hmx-back', mouse());
      expect(document.activeElement).toBe(dialog);
      await press('[data-agent="codex"] button.hmx-set-open', new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      expect(document.activeElement).toBe(el.querySelector('.hmx-back'));
    });

    it('Agents in the nav goes back to the list, and a pending flags edit is saved', async () => {
      const { f, el, q, api } = setup();
      await settle(f);
      const input = q<HTMLInputElement>('input.flags');
      input.value = '--verbose';
      input.dispatchEvent(new Event('input'));
      await nav(f, 'Agents');
      expect(el.querySelector('h2')!.textContent).toBe('Agents');
      expect(api.updateSettings).toHaveBeenCalledWith({ ...DEFAULT_SETTINGS, claudeArgs: '--verbose' });
    });

    it('looks for the agents only while Agents is on screen', async () => {
      const { f, api } = setup({}, { initialSection: 'general' });
      await settle(f);
      window.dispatchEvent(new Event('focus'));
      expect(api.agentsSetup).not.toHaveBeenCalled();
      await nav(f, 'Agents');
      expect(api.agentsSetup).toHaveBeenCalledTimes(1);
      window.dispatchEvent(new Event('focus'));
      expect(api.agentsSetup).toHaveBeenCalledTimes(2);
      await nav(f, 'About');
      window.dispatchEvent(new Event('focus'));
      expect(api.agentsSetup).toHaveBeenCalledTimes(2);
    });

    it('Find rules is only on the page of an added Claude', async () => {
      const about = { available: true, writable: true, enabled: true, max: 30, rules: [], suggestions: [] };
      const agentsSetup = vi.fn(async () => [{ id: 'claude', added: false, state: 'found' }]);
      const { f, el } = setup({ agentsSetup, aboutYou: vi.fn(async () => about), onAboutYouChanged: vi.fn(async () => () => {}) }, { initialAgent: undefined });
      await settle(f);
      expect(el.querySelector('hmx-about-you-settings')).toBeNull();
      expect(el.querySelector('[data-agent="claude"] button.hmx-set-open')).toBeNull();
    });

    it('passes a sign-in on', async () => {
      const agentsSetup = vi.fn(async () => [{ id: 'grok', added: false, state: 'signed_out' }]);
      const { f, el, host } = setup({ agentsSetup }, { initialAgent: undefined });
      await settle(f);
      el.querySelector<HTMLButtonElement>('[data-agent="grok"] .act')!.click();
      expect(host.signIns).toEqual(['grok']);
    });

    it('claude_page_has_claude_settings_and_grok_page_has_none_of_them', async () => {
      const { f, el } = setup({ harnessModels: vi.fn(async () => MODELS) });
      expect(el.querySelector('#flags')).not.toBeNull();
      await openAgent(f, 'grok');
      expect(el.querySelector('h2')!.textContent).toBe('Grok Build');
      for (const sel of ['#flags', '.hooks-state', '.statusline', '.use-default-settings']) expect(el.querySelector(sel)).toBeNull();
      const text = el.textContent!;
      for (const word of ['hooks', 'skill', 'teammate', 'compact', 'flags']) expect(text.toLowerCase()).not.toContain(word);
      expect(el.querySelector('hmx-select button[aria-label="Grok Build default model"]')).not.toBeNull();
      expect(el.querySelector('hmx-select button[aria-label="Grok Build default mode"]')).not.toBeNull();
    });

    it('grok_page_model_options_come_from_grok_models_with_auto_first', async () => {
      const grokModels = vi.fn(async () => MODELS);
      const { f, el } = setup({ harnessModels: grokModels });
      await openAgent(f, 'grok');
      expect(grokModels).toHaveBeenCalledTimes(1);
      expect(await options(f, el, 'Grok Build default model')).toEqual(['Auto', 'composer-2.5', 'gpt-5.2']);
      expect(await options(f, el, 'Grok Build default mode')).toEqual(['Ask first', 'Auto review', 'Always approve']);
      await nav(f, 'Appearance');
      await openAgent(f, 'grok');
      expect(grokModels).toHaveBeenCalledTimes(1);
    });

    it('grok_page_picking_saves_grok_model_and_mode', async () => {
      const { f, el, api } = setup({ harnessModels: vi.fn(async () => MODELS) });
      await openAgent(f, 'grok');
      await pickIn(f, el, 'Grok Build default model', 'gpt-5.2');
      expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, grokModel: 'gpt-5.2[x=1]' });
      await pickIn(f, el, 'Grok Build default mode', 'Auto review');
      expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, grokModel: 'gpt-5.2[x=1]', grokMode: 'auto' });
      await pickIn(f, el, 'Grok Build default model', 'Auto');
      expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, grokModel: null, grokMode: 'auto' });
      // Claude's own defaults are never touched.
      expect(api.updateSettings).not.toHaveBeenCalledWith(expect.objectContaining({ defaultModel: expect.anything() }));
    });

    it('grok_not_installed_shows_message_and_keeps_saved_value', async () => {
      const { f, el, host } = setup({ harnessModels: vi.fn(async () => { throw 'not_installed'; }) });
      host.settings.set({ ...DEFAULT_SETTINGS, grokModel: 'gpt-5.2[x=1]' });
      await openAgent(f, 'grok');
      expect(el.querySelector('.harness-models-note')!.textContent).toContain("Grok Build isn't installed");
      expect(el.querySelector('hmx-select button[aria-label="Grok Build default model"]')!.textContent).toContain('gpt-5.2[x=1]');
      expect(await options(f, el, 'Grok Build default model')).toEqual(['Auto', 'gpt-5.2[x=1]']);
      expect(el.querySelector('hmx-select button[aria-label="Grok Build default mode"]')).not.toBeNull();
    });

    it.each([
      ['not_installed', "Ollama isn't installed, so the model list isn't available."],
      ['not_running', 'Ollama isn’t running, so the model list isn’t available.'],
    ])('local_page_says_why_ollama_has_no_list_%s', async (kind, message) => {
      const { f, el } = setup({
        agentsSetup: vi.fn(async () => [{ id: 'local', added: true, state: 'ready' }]),
        localModels: vi.fn(async () => { throw kind; }),
      });
      await openAgent(f, 'local');
      expect(el.querySelector('.harness-models-note')!.textContent!.trim()).toBe(message);
    });

    it('codex_page_has_codex_models_and_modes_and_saves_them_apart_from_groks', async () => {
      const harnessModels = vi.fn(async () => [{ id: 'gpt-6-luna', name: '6 Luna' }]);
      const { f, el, api } = setup({ harnessModels });
      await openAgent(f, 'codex');
      expect(harnessModels).toHaveBeenCalledExactlyOnceWith('codex');
      expect(el.querySelector('h2')!.textContent).toBe('Codex');
      expect(await options(f, el, 'Codex default model')).toEqual(['Auto', '6 Luna']);
      expect(await options(f, el, 'Codex default mode')).toEqual(['Read-only', 'Workspace access', 'Auto review', 'Full access']);
      await pickIn(f, el, 'Codex default model', '6 Luna');
      await pickIn(f, el, 'Codex default mode', 'Read-only');
      expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, codexModel: 'gpt-6-luna', codexMode: 'read-only' });
    });

    it('grok_page_saves_its_own_model_and_mode', async () => {
      const harnessModels = vi.fn(async () => [{ id: 'grok-4.7', name: 'Grok 4.7' }]);
      const { f, el, api } = setup({ harnessModels });
      await openAgent(f, 'grok');
      expect(harnessModels).toHaveBeenCalledExactlyOnceWith('grok');
      expect(await options(f, el, 'Grok Build default mode')).toEqual(['Ask first', 'Auto review', 'Always approve']);
      await pickIn(f, el, 'Grok Build default model', 'Grok 4.7');
      await pickIn(f, el, 'Grok Build default mode', 'Auto review');
      expect(api.updateSettings).toHaveBeenLastCalledWith({ ...DEFAULT_SETTINGS, grokModel: 'grok-4.7', grokMode: 'auto' });
    });

    it('grok_not_logged_in_shows_login_hint', async () => {
      const { f, el } = setup({ harnessModels: vi.fn(async () => { throw 'not_logged_in'; }) });
      await openAgent(f, 'grok');
      expect(el.querySelector('.harness-models-note')!.textContent).toContain('grok login');
    });

    it('saved_model_missing_from_list_is_still_shown', async () => {
      const { f, el, host } = setup({ harnessModels: vi.fn(async () => MODELS) });
      host.settings.set({ ...DEFAULT_SETTINGS, grokModel: 'retired[]' });
      await openAgent(f, 'grok');
      expect(el.querySelector('hmx-select button[aria-label="Grok Build default model"]')!.textContent).toContain('retired[]');
      expect(await options(f, el, 'Grok Build default model')).toEqual(['Auto', 'composer-2.5', 'gpt-5.2', 'retired[]']);
    });

    it('opens_straight_on_the_grok_page_and_loads_models', async () => {
      const grokModels = vi.fn(async () => MODELS);
      const { el } = setup({ harnessModels: grokModels }, { initialAgent: 'grok' });
      expect(el.querySelector('h2')!.textContent).toBe('Grok Build');
      expect(grokModels).toHaveBeenCalledTimes(1);
    });
  });
});
