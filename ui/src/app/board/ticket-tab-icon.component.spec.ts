import { Component } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { AgentDto, TicketDto } from '../api.service';
import { TicketTabIconComponent } from './ticket-tab-icon.component';

@Component({
  imports: [TicketTabIconComponent],
  template: `<hmx-ticket-tab-icon [ticket]="ticket" [planner]="planner" />`,
})
class Host {
  ticket: TicketDto | null = null;
  planner: AgentDto | null = null;
}

const t = (p: Partial<TicketDto>): TicketDto => ({ id: 3, state: 'backlog', planApprovedMs: null, ...p }) as TicketDto;

function render(h: Partial<Host>): HTMLElement {
  const f = TestBed.createComponent(Host);
  Object.assign(f.componentInstance, h);
  f.detectChanges();
  return f.nativeElement as HTMLElement;
}

describe('TicketTabIconComponent', () => {
  it('shows_agent_icon_with_plan_badge_while_planning', () => {
    const el = render({ ticket: t({}), planner: { id: 'p', name: 'Planning', status: 'running', kind: 'acp', planOf: 'T-3' } });
    expect(el.querySelector('hmx-agent-icon .ic-plan')).not.toBeNull();
    expect(el.querySelector('.glyph')).toBeNull();
  });

  it('shows_card_glyph_with_running_dot_for_in_progress', () => {
    const el = render({ ticket: t({ state: 'in_progress' }) });
    expect(el.querySelector('.glyph')).not.toBeNull();
    expect(el.querySelector('.dot')?.getAttribute('data-dot')).toBe('running');
  });

  it('blocked_ticket_dot_is_needs_you', () => {
    const el = render({ ticket: t({ state: 'blocked' }) });
    expect(el.querySelector('.dot')?.getAttribute('data-dot')).toBe('needs_you');
  });

  it('unknown ticket shows the glyph with an idle dot', () => {
    const el = render({ ticket: null });
    expect(el.querySelector('.dot')?.getAttribute('data-dot')).toBe('idle');
  });
});
