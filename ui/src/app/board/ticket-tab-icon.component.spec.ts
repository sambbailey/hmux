import { TestBed } from '@angular/core/testing';
import { AgentDto, TicketDto, WorkspaceDto } from '../api.service';
import { openTicket } from '../overview/testing';
import { LOCAL } from '../transport-routing';
import { WorkspaceStore } from '../workspace-store';
import { TicketTabIconComponent } from './ticket-tab-icon.component';
import { ticketLookups } from './ticket-tab-icon.testing';

const t = (p: Partial<TicketDto>): TicketDto => ({ id: 3, state: 'backlog', planApprovedMs: null, ...p }) as TicketDto;
const planner: AgentDto = { id: 'p', name: 'Planning', status: 'running', kind: 'acp', planOf: 'T-3' };

function render(agents: AgentDto[], lookups: Parameters<typeof ticketLookups>[0]) {
  TestBed.configureTestingModule({ providers: ticketLookups(lookups) });
  const store = TestBed.inject(WorkspaceStore);
  store.workspaces.set([{ id: 'w', name: 'w', path: '/w', agents, groups: [] } as WorkspaceDto]);
  const f = TestBed.createComponent(TicketTabIconComponent);
  f.componentRef.setInput('workspace', 'w');
  f.componentRef.setInput('ticket', 3);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  return { f, el, store, dot: () => el.querySelector('.dot')?.getAttribute('data-dot') };
}

describe('TicketTabIconComponent', () => {
  it('while planning it is the planning chat, with its status as it changes', () => {
    const { f, el, store, dot } = render([planner], { board: [t({})] });
    expect(el.querySelector('hmx-agent-icon .ic-plan')).not.toBeNull();
    expect(el.querySelector('.glyph')).toBeNull();
    expect(dot()).toBe('running');
    store.setStatus('p', 'done');
    f.detectChanges();
    expect(dot()).toBe('done');
  });

  it('shows the planner where the board is not loaded', () => {
    const { el, dot } = render([planner], {});
    expect(el.querySelector('.ic-plan')).not.toBeNull();
    expect(dot()).toBe('running');
  });

  it('past planning it is a card with the ticket’s own status', () => {
    const { el, dot } = render([planner], { board: [t({ state: 'in_progress' })] });
    expect(el.querySelector('.glyph')).not.toBeNull();
    expect(dot()).toBe('running');
  });

  it('a ticket at its checks wears their dot, on the board and in Overview', () => {
    for (const [state, want] of [['waiting', 'limited'], ['running', 'checks']] as const) {
      const checks = { state, sinceMs: 0 };
      expect(render([], { board: [t({ state: 'in_progress', checks })] }).dot()).toBe(want);
      TestBed.resetTestingModule();
      expect(render([], { open: [{ connection: LOCAL, t: openTicket({ id: 3, workspaceId: 'w', state: 'review', checks }) }] }).dot()).toBe(want);
      TestBed.resetTestingModule();
    }
  });

  it('a blocked ticket needs you, also where the board is not loaded', () => {
    const { el, dot } = render([planner], { open: [{ connection: LOCAL, t: openTicket({ id: 3, workspaceId: 'w', state: 'blocked' }) }] });
    expect(el.querySelector('.glyph')).not.toBeNull();
    expect(dot()).toBe('needs_you');
  });

  it('an unknown ticket is a card with an idle dot', () => {
    const { el, dot } = render([], {});
    expect(el.querySelector('.glyph')).not.toBeNull();
    expect(dot()).toBe('idle');
  });
});
