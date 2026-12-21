import { TestBed } from '@angular/core/testing';
import { TicketDto } from '../api.service';
import { TicketDocComponent } from './ticket-doc.component';

const base = (over: Partial<TicketDto> = {}): TicketDto => ({
  id: 7, title: 'Invite users', description: 'Send a link', acceptance: '', state: 'backlog', subStatus: null, position: 0,
  blockedKind: null, blockedDetail: null, createdByLabel: null, proposed: false, progress: null, behindBase: false,
  createdMs: 0, updatedMs: 0, agentId: null, branch: null, diffStat: null, checksFailing: false, retries: 0,
  design: '', plan: [], planApprovedMs: null, planChange: null, planStage: 'talk', ...over,
}) as TicketDto;

const step = { n: 1, title: 'Add table', files: ['a.py'], newFiles: [], change: 'x', check: 'y', status: 'todo', sub: null } as any;

function render(inputs: Record<string, unknown>) {
  const f = TestBed.createComponent(TicketDocComponent);
  for (const [k, v] of Object.entries(inputs)) f.componentRef.setInput(k, v);
  f.detectChanges();
  return { f, el: f.nativeElement as HTMLElement, c: f.componentInstance };
}
const btn = (el: HTMLElement, text: string) => [...el.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.includes(text)) ?? null;

describe('TicketDocComponent', () => {
  it('plan_mode_hides_approve_until_plan_exists', () => {
    expect(btn(render({ ticket: base(), mode: 'plan' }).el, 'Approve and start')).toBeNull();
    expect(btn(render({ ticket: base({ plan: [step], planStage: 'plan' }), mode: 'plan' }).el, 'Approve and start')).not.toBeNull();
  });

  it('plan_mode_approve_disabled_while_planner_working', () => {
    const { el } = render({ ticket: base({ plan: [step], planStage: 'plan' }), mode: 'plan', plannerWorking: true });
    expect(btn(el, 'Approve and start')!.disabled).toBe(true);
  });

  it('solo_mode_shows_description_done_when_and_start', () => {
    const { el } = render({ ticket: base(), mode: 'solo' });
    expect(el.textContent).toContain('Description');
    expect(el.textContent).toContain('Done when');
    expect(btn(el, 'Start')).not.toBeNull();
    expect(el.querySelector('.meta, .ttl')).toBeNull();
  });


  it('plan mode is read-only (no edit on click)', () => {
    const { f, el } = render({ ticket: base({ planStage: 'design', design: 'D', description: 'x' }), mode: 'plan' });
    el.querySelector<HTMLElement>('.md')!.click();
    f.detectChanges();
    expect(el.querySelector('textarea')).toBeNull();
  });
});
