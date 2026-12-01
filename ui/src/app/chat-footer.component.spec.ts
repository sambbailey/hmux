import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { AcpConfigOption, AgentDto, HmuxApi } from './api.service';
import { ChatFooterComponent } from './chat-footer.component';

@Component({
  imports: [ChatFooterComponent],
  template: `<hmx-chat-footer [agent]="agent()" [config]="config()" [busy]="busy()" (failed)="errors.push($event)" (compact)="events.push('compact')" (handoff)="events.push('handoff')" />`,
})
class Host {
  agent = signal<AgentDto>({ id: 'a1', name: 'Claude', status: 'idle', kind: 'acp' });
  config = signal<AcpConfigOption[]>([]);
  busy = signal(false);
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
const api = {
  acpSetConfig: vi.fn().mockResolvedValue(undefined),
  onAcpConfigError: vi.fn((cb: (e: { agentId: string; message: string }) => void) => ((fireError = cb), Promise.resolve(() => {}))),
};
beforeEach(() => {
  api.acpSetConfig.mockReset().mockResolvedValue(undefined);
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
      expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'mode', 'bypassPermissions');
    });

    it('before config: dimmed disabled Default with a hint for model and effort; no mode picker', async () => {
      const { pills } = await withCfg([]);
      expect(pills().map((p) => p.textContent!.trim())).toEqual(['Default', 'Default']);
      for (const p of pills()) {
        expect((p as HTMLButtonElement).disabled).toBe(true);
        expect(p.getAttribute('title')).toBe('Starts with your first message');
      }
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
      expect(api.acpSetConfig).toHaveBeenCalledWith('a1', 'model', 'default');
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

    it('are disabled while the tab is busy, with the busy hint', async () => {
      const { pills } = await withCfg(CFG, true);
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
