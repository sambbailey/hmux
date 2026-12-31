import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { vi } from 'vitest';
import { AgentDto, AuthStatus, HmuxApi } from './api.service';
import { PaneActions } from './pane-actions.service';
import { PickerShortcuts } from './picker-shortcuts.service';
import { PaneMenuComponent } from './pane-menu.component';
import { ClaudeHere } from './claude-here.service';

const chat: AgentDto = { id: 'c1', name: 'Claude', status: 'idle', kind: 'acp', acpAgent: 'claude', model: 'Opus 5.5', effort: 'high' };
const code: AgentDto = { id: 'k1', name: 'Claude Code', status: 'idle', kind: 'claude', model: 'Opus 5.5', effort: 'high' };
const shell: AgentDto = { id: 's1', name: 'Terminal', status: 'idle', kind: 'shell' };
const me: AuthStatus = { loggedIn: true, email: 'sam@example.com', orgName: 'Acme', plan: 'Max' };

@Component({
  imports: [PaneMenuComponent],
  template: `<hmx-pane-menu [agent]="agent()" [mode]="mode()" /><button class="outside">x</button>`,
})
class Host {
  agent = signal<AgentDto>(chat);
  mode = signal(false);
}

async function setup(agent: AgentDto, auth: Partial<AuthStatus> = me, apiOver: Record<string, unknown> = {}) {
  const api = {
    authStatus: vi.fn(async () => ({ ...me, ...auth })),
    authLogin: vi.fn(async () => ({ type: 'done' })),
    authLogout: vi.fn(async () => {}),
    ...apiOver,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const acts: unknown[][] = [];
  TestBed.inject(PaneActions).handle((...a) => acts.push(a));
  const f = TestBed.createComponent(Host);
  f.componentInstance.agent.set(agent);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  const btn = () => el.querySelector<HTMLButtonElement>('button[aria-label="More actions"]')!;
  const menu = () => el.querySelector<HTMLElement>('[role=menu]');
  const labels = () => Array.from(el.querySelectorAll('.mi .t')).map((t) => t.textContent!.trim());
  const item = (label: string) => Array.from(el.querySelectorAll<HTMLButtonElement>('.mi')).find((b) => b.querySelector('.t')!.textContent!.trim() === label)!;
  const open = async () => {
    btn().click();
    await settle();
  };
  return { f, el, api, acts, settle, btn, menu, labels, item, open };
}

describe('PaneMenuComponent', () => {
  it("a tab that runs on another Mac says so and offers no account actions", async () => {
    const t = await setup({ ...chat, runOn: { appId: 'app-2', name: 'Laptop' } });
    TestBed.inject(ClaudeHere).install.set({ id: 'app-1', name: 'Studio' });
    await t.open();
    expect(t.el.querySelector('.em')!.textContent).toBe('Runs on Laptop');
    expect(t.el.querySelector('.org')!.textContent).toBe("Uses that Mac's Claude account");
    expect(t.labels()).not.toContain('Log Out');
    expect(t.labels()).not.toContain('Switch Account…');
    expect(t.api.authStatus).not.toHaveBeenCalled();
  });

  it("a tab that runs on this Mac has this Mac's account", async () => {
    const t = await setup({ ...chat, runOn: { appId: 'app-1', name: 'Studio' } });
    TestBed.inject(ClaudeHere).install.set({ id: 'app-1', name: 'Studio' });
    await t.open();
    expect(t.el.querySelector('.em')!.textContent).toBe('sam@example.com');
    expect(t.labels()).toContain('Switch Account…');
  });

  it('Claude chat: account card, model rows, agent rows, Remove', async () => {
    const t = await setup(chat);
    expect(t.btn().getAttribute('aria-expanded')).toBe('false');
    await t.open();
    expect(t.btn().getAttribute('aria-expanded')).toBe('true');
    expect(t.el.querySelector('.em')!.textContent).toBe('sam@example.com');
    expect(t.el.querySelector('.org')!.textContent).toBe('Acme · Max');
    expect(t.el.querySelector('.av')!.textContent).toBe('S');
    expect(t.labels()).toEqual(['Switch Account…', 'Log Out', 'Model', 'Effort', 'Mode', 'Rename…', 'Reload Agent', 'Stop', 'Remove Agent']);
    expect(t.item('Model').querySelector('.v')!.textContent).toBe('Opus 5.5');
    expect(t.item('Effort').querySelector('.v')!.textContent).toBe('High');
    expect(t.item('Remove Agent').classList).toContain('danger');
    expect(document.activeElement).toBe(t.item('Switch Account…'));
  });

  it('Claude Code tab: Restart instead of Reload, no Mode', async () => {
    const t = await setup(code);
    await t.open();
    expect(t.labels()).toEqual(['Switch Account…', 'Log Out', 'Model', 'Effort', 'Rename…', 'Restart', 'Stop', 'Remove Agent']);
  });

  it('Terminal tab: agent rows only, no account', async () => {
    const t = await setup(shell);
    await t.open();
    expect(t.el.querySelector('.acct')).toBeNull();
    expect(t.labels()).toEqual(['Rename…', 'Restart', 'Stop', 'Remove Agent']);
    expect(t.api.authStatus).not.toHaveBeenCalled();
  });

  it('logged out: Log In… and Log Out disabled', async () => {
    const t = await setup(chat, { loggedIn: false, email: null, orgName: null, plan: null });
    await t.open();
    expect(t.el.querySelector('.em')!.textContent).toBe('Not logged in');
    expect(t.item('Log In…')).toBeTruthy();
    expect(t.item('Log Out').disabled).toBe(true);
  });

  it('Stop is disabled on a stopped agent', async () => {
    const t = await setup({ ...shell, status: 'stopped' });
    await t.open();
    expect(t.item('Stop').disabled).toBe(true);
  });

  it('agent rows go to the app and close the menu', async () => {
    const t = await setup(chat);
    for (const [label, action] of [['Rename…', 'rename'], ['Reload Agent', 'reload'], ['Stop', 'stop'], ['Remove Agent', 'remove']] as const) {
      await t.open();
      t.item(label).click();
      await t.settle();
      expect(t.menu()).toBeNull();
      expect(t.acts.at(-1)?.slice(0, 2)).toEqual([action, chat]);
    }
  });

  it('Model / Effort / Mode ask for that picker on this agent', async () => {
    const t = await setup(chat);
    const pickers = TestBed.inject(PickerShortcuts);
    for (const [label, category] of [['Model', 'model'], ['Effort', 'thought_level'], ['Mode', 'mode']] as const) {
      await t.open();
      t.item(label).click();
      await t.settle();
      expect(pickers.request()).toEqual(expect.objectContaining({ agentId: 'c1', category }));
    }
  });

  it('Switch Account… logs in; needs_terminal hands over to the app', async () => {
    const t = await setup(code, me, { authLogin: vi.fn(async () => ({ type: 'needs_terminal' })) });
    await t.open();
    t.item('Switch Account…').click();
    await t.settle();
    expect(t.api.authLogin).toHaveBeenCalled();
    expect(t.acts.at(-1)?.slice(0, 2)).toEqual(['login-terminal', code]);
  });

  it('a failed Log Out is reported to the app', async () => {
    const err = new Error('nope');
    const t = await setup(chat, me, { authLogout: vi.fn(async () => Promise.reject(err)) });
    await t.open();
    t.item('Log Out').click();
    await t.settle();
    expect(t.acts.at(-1)).toEqual(['logout-failed', chat, err]);
  });

  it('Esc, outside click and a second click close it; arrows move between rows', async () => {
    const t = await setup(shell);
    await t.open();
    t.menu()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    expect(document.activeElement).toBe(t.item('Restart'));
    t.menu()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true }));
    expect(document.activeElement).toBe(t.item('Remove Agent'));
    t.menu()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await t.settle();
    expect(t.menu()).toBeNull();
    expect(document.activeElement).toBe(t.btn());
    await t.open();
    t.el.querySelector('.outside')!.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    await t.settle();
    expect(t.menu()).toBeNull();
    await t.open();
    await t.open();
    expect(t.menu()).toBeNull();
  });

  describe('a linked terminal', () => {
    const link = { agentId: 'c1', name: 'Fix login', guide: false, opened: false };
    const can = { terminalUses: vi.fn(async () => []), setTerminalGuide: vi.fn(async () => {}) };

    it('a plain terminal offers Link to agent…, which opens the list in the menu’s place', async () => {
      const t = await setup(shell, me, can);
      await t.open();
      await t.settle();
      expect(t.labels()).toContain('Link to agent…');
      t.item('Link to agent…').click();
      await t.settle();
      expect(t.el.querySelector('hmx-link-agent-menu [role=menu]')).toBeTruthy();
      expect(t.el.querySelectorAll('[role=menu]').length).toBe(1);
      t.menu()!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      await t.settle();
      expect(t.menu()).toBeNull();
      expect(document.activeElement).toBe(t.btn());
    });

    it('not on a chat, not while Claude runs in it, not on a runtime that has none', async () => {
      for (const [a, api] of [[chat, can], [{ ...shell, claudeActive: true }, can], [shell, { terminalUses: async () => Promise.reject(new Error('unknown')) }]] as const) {
        const t = await setup(a, me, api);
        await t.open();
        await t.settle();
        expect(t.labels()).not.toContain('Link to agent…');
        TestBed.resetTestingModule();
      }
    });

    it('linked, the row names its agent, also while Claude runs in it: that is where Unlink is', async () => {
      const t = await setup({ ...shell, claudeActive: true, link }, me, can);
      await t.open();
      await t.settle();
      expect(t.item('Linked to').querySelector('.v')!.textContent).toBe('Fix login');
    });

    it('has Drive and Guide where the status line has no room for them', async () => {
      const t = await setup({ ...shell, link }, me, can);
      await t.open();
      expect(t.labels()).not.toContain('Guide');
      t.btn().click();
      t.f.componentInstance.mode.set(true);
      await t.settle();
      await t.open();
      expect(t.item('Drive').querySelector('.v')!.textContent).toBe('✓');
      t.item('Guide').click();
      expect(can.setTerminalGuide).toHaveBeenCalledWith('s1', true);
    });
  });
});
