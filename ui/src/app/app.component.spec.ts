import { TestBed } from '@angular/core/testing';
import { Component, input } from '@angular/core';
import { AppComponent } from './app.component';
import { AgmenApi, StateDto } from './api.service';
import { TerminalPaneComponent } from './terminal-pane.component';
import { AgentMenuAction, AgentMenuService } from './agent-menu.service';
import { vi } from 'vitest';

@Component({ selector: 'agm-terminal-pane', template: '' })
class StubPane {
  agentId = input.required<string>();
}

let menu: {
  show: ReturnType<typeof vi.fn>;
  confirmRemove: ReturnType<typeof vi.fn>;
  pick?: (a: AgentMenuAction) => void;
};

function setup(
  state: StateDto,
  over: Record<string, unknown> = {},
  confirm = true,
) {
  const handlers: Record<string, (e: any) => void> = {};
  menu = {
    show: vi.fn(async (_agent: unknown, onAction: (a: AgentMenuAction) => void) => {
      menu.pick = onAction;
    }),
    confirmRemove: vi.fn(async () => confirm),
  };
  const api = {
    removeAgent: vi.fn(async () => {}),
    renameAgent: vi.fn(async (id: string, name: string) => ({ id, name: name.trim(), status: 'running' })),
    restartAgent: vi.fn(async () => {}),
    stopAgent: vi.fn(async () => {}),
    getState: async () => state,
    appVersion: async () => '0.1.0 · abc1234',
    createWorkspace: async () => ({}),
    createAgent: async () => ({}),
    ...over,
    onAgentStatus: async (cb: any) => ((handlers['status'] = cb), () => {}),
    onFocusAgent: async (cb: any) => ((handlers['focus'] = cb), () => {}),
    onPaneExited: async () => () => {},
    onAgentRemoved: async (cb: any) => ((handlers['removed'] = cb), () => {}),
    onAgentUpdated: async (cb: any) => ((handlers['updated'] = cb), () => {}),
  };
  TestBed.configureTestingModule({
    providers: [
      { provide: AgmenApi, useValue: api },
      { provide: AgentMenuService, useValue: menu },
    ],
  });
  TestBed.overrideComponent(AppComponent, {
    remove: { imports: [TerminalPaneComponent] },
    add: { imports: [StubPane] },
  });
  return Object.assign(handlers, { api });
}

const twoAgents: StateDto = {
  workspaces: [
    {
      id: 'w1',
      name: 'Scran',
      path: '/x',
      agents: [
        { id: 'a1', name: 'agent 1', status: 'running' },
        { id: 'a2', name: 'agent 2', status: 'needs_you' },
      ],
    },
  ],
};

function rows(f: { nativeElement: HTMLElement }): HTMLElement[] {
  return Array.from(f.nativeElement.querySelectorAll('li.row'));
}

function renameInput(f: { nativeElement: HTMLElement }): HTMLInputElement {
  const el = f.nativeElement.querySelector('input.rename') as HTMLInputElement | null;
  expect(el).toBeTruthy();
  return el!;
}

async function settle(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
  await f.whenStable();
}

/** Right-click row `i` and pick `action` from the (mocked) native menu. */
async function openMenu(f: any, i: number, action: AgentMenuAction) {
  rows(f)[i].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
  await settle(f);
  menu.pick!(action);
  await settle(f);
}

async function render() {
  const f = TestBed.createComponent(AppComponent);
  await f.whenStable();
  f.detectChanges();
  await f.whenStable();
  return f;
}

describe('AppComponent', () => {
  it('shows_version_in_sidebar_footer', async () => {
    setup(twoAgents);
    const f = await render();
    expect((f.nativeElement as HTMLElement).querySelector('aside .version')?.textContent).toContain(
      'v0.1.0 · abc1234',
    );
  });

  it('shows_create_form_when_no_workspace', async () => {
    setup({ workspaces: [] });
    const f = await render();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('form')).toBeTruthy();
    expect(el.textContent).toContain('Create');
  });

  it('lists_agents_with_status', async () => {
    setup(twoAgents);
    const f = await render();
    const rows = Array.from((f.nativeElement as HTMLElement).querySelectorAll('li.row'));
    expect(rows.length).toBe(2);
    expect(rows[0].textContent).toContain('Running');
    expect(rows[1].textContent).toContain('Needs you');
  });

  it('status_event_updates_row', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['status']({ agentId: 'a1', status: 'done' });
    f.detectChanges();
    await f.whenStable();
    const rows = (f.nativeElement as HTMLElement).querySelectorAll('li.row');
    expect(rows[0].textContent).toContain('Done');
  });

  it('focus_event_selects_agent', async () => {
    const h = setup(twoAgents);
    const f = await render();
    expect(f.componentInstance.selectedId()).toBe('a1');
    h['focus']({ agentId: 'a2' });
    expect(f.componentInstance.selectedId()).toBe('a2');
  });

  it('contextmenu_opens_agent_menu_for_that_agent', async () => {
    setup(twoAgents);
    const f = await render();
    const row = rows(f)[1];
    const ev = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    row.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    expect(menu.show).toHaveBeenCalledTimes(1);
    expect(menu.show.mock.calls[0][0]).toMatchObject({ id: 'a2', name: 'agent 2' });
  });

  it('rename_enter_saves', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 0, 'rename');
    const input = renameInput(f);
    expect(input.value).toBe('agent 1');
    input.value = '  builder ';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledWith('a1', '  builder ');
    expect(f.nativeElement.querySelector('input.rename')).toBeNull();
    expect(rows(f)[0].textContent).toContain('builder');
  });

  it('rename_escape_cancels', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 0, 'rename');
    const input = renameInput(f);
    input.value = 'other';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    input.dispatchEvent(new FocusEvent('blur'));
    await settle(f);
    expect(h.api.renameAgent).not.toHaveBeenCalled();
    expect(f.nativeElement.querySelector('input.rename')).toBeNull();
    expect(rows(f)[0].textContent).toContain('agent 1');
  });

  it('rename_blur_saves_and_blank_is_ignored', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 1, 'rename');
    renameInput(f).value = 'two';
    renameInput(f).dispatchEvent(new FocusEvent('blur'));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledWith('a2', 'two');
    await openMenu(f, 1, 'rename');
    renameInput(f).value = '   ';
    renameInput(f).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledTimes(1);
    expect(rows(f)[1].textContent).toContain('two');
  });

  it('agent_updated_event_renames_row', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['updated']({ agentId: 'a2', name: 'reviewer' });
    await settle(f);
    expect(rows(f)[1].textContent).toContain('reviewer');
  });

  it('remove_confirmed_drops_row_and_selects_next', async () => {
    const h = setup(twoAgents);
    const f = await render();
    expect(f.componentInstance.selectedId()).toBe('a1');
    await openMenu(f, 0, 'remove');
    expect(menu.confirmRemove).toHaveBeenCalledWith(expect.objectContaining({ id: 'a1' }));
    expect(h.api.removeAgent).toHaveBeenCalledWith('a1');
    expect(rows(f).length).toBe(1);
    expect(f.componentInstance.selectedId()).toBe('a2');
    // The backend event for the same agent is harmless.
    h['removed']({ agentId: 'a1' });
    await settle(f);
    expect(rows(f).length).toBe(1);
  });

  it('remove_cancelled_keeps_agent', async () => {
    const h = setup(twoAgents, {}, false);
    const f = await render();
    await openMenu(f, 0, 'remove');
    expect(h.api.removeAgent).not.toHaveBeenCalled();
    expect(rows(f).length).toBe(2);
  });

  it('removing_last_selected_agent_selects_previous_then_none', async () => {
    const h = setup(twoAgents);
    const f = await render();
    f.componentInstance.select('a2');
    h['removed']({ agentId: 'a2' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a1');
    h['removed']({ agentId: 'a1' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBeNull();
    expect(rows(f).length).toBe(0);
  });

  it('removing_unselected_agent_keeps_selection', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['removed']({ agentId: 'a2' });
    await settle(f);
    expect(f.componentInstance.selectedId()).toBe('a1');
  });

  it('restart_and_stop_invoke_api', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 1, 'restart');
    expect(h.api.restartAgent).toHaveBeenCalledWith('a2');
    await openMenu(f, 1, 'stop');
    expect(h.api.stopAgent).toHaveBeenCalledWith('a2');
  });

  it('restart_keeps_status_events_from_the_backend', async () => {
    // The backend emits idle itself; a newer event (a hook saying running)
    // that lands before the invoke resolves must not be clobbered.
    let h: Record<string, (e: any) => void> = {};
    h = setup(twoAgents, {
      restartAgent: vi.fn(async (id: string) => {
        h['status']({ agentId: id, status: 'idle' });
        h['status']({ agentId: id, status: 'running' });
      }),
    });
    const f = await render();
    await openMenu(f, 1, 'restart');
    expect(rows(f)[1].textContent).toContain('Running');
  });

  it('remove_cancelled_makes_no_api_call', async () => {
    const h = setup(twoAgents, {}, false);
    const f = await render();
    await openMenu(f, 1, 'remove');
    for (const m of [h.api.removeAgent, h.api.stopAgent, h.api.restartAgent, h.api.renameAgent]) {
      expect(m).not.toHaveBeenCalled();
    }
    expect(f.componentInstance.error()).toBeNull();
  });

  it('rename_enter_then_blur_saves_once', async () => {
    const h = setup(twoAgents);
    const f = await render();
    await openMenu(f, 0, 'rename');
    const input = renameInput(f);
    input.value = 'builder';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    input.dispatchEvent(new FocusEvent('blur'));
    await settle(f);
    expect(h.api.renameAgent).toHaveBeenCalledTimes(1);
  });

  it('shows_error_when_create_workspace_fails', async () => {
    setup(
      { workspaces: [] },
      {
        createWorkspace: async () => {
          throw '/nope is not an existing directory';
        },
      },
    );
    const f = await render();
    f.componentInstance.formName = 'x';
    f.componentInstance.formPath = '/nope';
    await f.componentInstance.create(new Event('submit'));
    f.detectChanges();
    expect((f.nativeElement as HTMLElement).textContent).toContain('/nope is not an existing directory');
  });

  it('shows_error_when_new_agent_fails', async () => {
    setup(twoAgents, {
      createAgent: async () => {
        throw 'tmux new-session failed';
      },
    });
    const f = await render();
    await f.componentInstance.newAgent();
    f.detectChanges();
    expect((f.nativeElement as HTMLElement).textContent).toContain('tmux new-session failed');
  });
  it('pane_header_shows_selected_agent', async () => {
    const h = setup(twoAgents);
    const f = await render();
    const head = () => (f.nativeElement as HTMLElement).querySelector('.pane-head');
    expect(head()?.textContent).toContain('agent 1');
    expect(head()?.textContent).toContain('Running');
    // The path lives in the sidebar only, so the name gets the room.
    expect(head()?.textContent).not.toContain('/x');
    h['status']({ agentId: 'a1', status: 'needs_you' });
    f.detectChanges();
    await f.whenStable();
    expect(head()?.textContent).toContain('Needs you');
  });

  it('empty_workspace_offers_new_agent', async () => {
    const createAgent = vi.fn(async () => ({ id: 'a9', name: 'agent 9', status: 'idle' }));
    setup({ workspaces: [{ id: 'w1', name: 'Scran', path: '/x', agents: [] }] }, { createAgent });
    const f = await render();
    const el = f.nativeElement as HTMLElement;
    const empty = el.querySelector('main .empty');
    expect(empty?.textContent).toContain('No agents yet');
    // Said once, in the main empty state, not again in the sidebar.
    expect(el.querySelector('aside')?.textContent).not.toContain('No agents yet');
    expect(el.querySelector('.pane-head')).toBeNull();
    (empty!.querySelector('button') as HTMLButtonElement).click();
    await settle(f);
    expect(createAgent).toHaveBeenCalledWith('w1');
    expect(rows(f).length).toBe(1);
  });

  it('no_selection_shows_hint', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['removed']({ agentId: 'a1' });
    h['removed']({ agentId: 'a2' });
    f.detectChanges();
    await f.whenStable();
    expect((f.nativeElement as HTMLElement).querySelector('main .empty')?.textContent).toContain(
      'No agents yet',
    );
    f.componentInstance.workspaces.set(twoAgents.workspaces);
    f.componentInstance.selectedId.set(null);
    f.detectChanges();
    await f.whenStable();
    expect((f.nativeElement as HTMLElement).querySelector('main .empty')?.textContent).toContain(
      'No agent selected',
    );
  });
});
