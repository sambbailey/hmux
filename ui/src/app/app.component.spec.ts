import { TestBed } from '@angular/core/testing';
import { Component, input } from '@angular/core';
import { AppComponent } from './app.component';
import { AgmenApi, StateDto } from './api.service';
import { TerminalPaneComponent } from './terminal-pane.component';

@Component({ selector: 'agm-terminal-pane', template: '' })
class StubPane {
  agentId = input.required<string>();
}

function setup(state: StateDto, over: Record<string, unknown> = {}) {
  const handlers: Record<string, (e: any) => void> = {};
  const api = {
    getState: async () => state,
    appVersion: async () => '0.1.0 · abc1234',
    createWorkspace: async () => ({}),
    createAgent: async () => ({}),
    ...over,
    onAgentStatus: async (cb: any) => ((handlers['status'] = cb), () => {}),
    onFocusAgent: async (cb: any) => ((handlers['focus'] = cb), () => {}),
    onPaneExited: async () => () => {},
  };
  TestBed.configureTestingModule({ providers: [{ provide: AgmenApi, useValue: api }] });
  TestBed.overrideComponent(AppComponent, {
    remove: { imports: [TerminalPaneComponent] },
    add: { imports: [StubPane] },
  });
  return handlers;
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

async function render() {
  const f = TestBed.createComponent(AppComponent);
  await f.whenStable();
  f.detectChanges();
  await f.whenStable();
  return f;
}

describe('AppComponent', () => {
  it('shows_app_version', async () => {
    setup(twoAgents);
    const f = await render();
    expect((f.nativeElement as HTMLElement).querySelector('.version')?.textContent).toContain(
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
    expect(rows[0].textContent).toContain('running');
    expect(rows[1].textContent).toContain('needs_you');
  });

  it('status_event_updates_row', async () => {
    const h = setup(twoAgents);
    const f = await render();
    h['status']({ agentId: 'a1', status: 'done' });
    f.detectChanges();
    await f.whenStable();
    const rows = (f.nativeElement as HTMLElement).querySelectorAll('li.row');
    expect(rows[0].textContent).toContain('done');
  });

  it('focus_event_selects_agent', async () => {
    const h = setup(twoAgents);
    const f = await render();
    expect(f.componentInstance.selectedId()).toBe('a1');
    h['focus']({ agentId: 'a2' });
    expect(f.componentInstance.selectedId()).toBe('a2');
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
});
