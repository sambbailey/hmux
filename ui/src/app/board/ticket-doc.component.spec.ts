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

  it('plan_mode_stage_dots_follow_planStage', () => {
    const { el } = render({ ticket: base({ planStage: 'design' }), mode: 'plan' });
    expect(el.querySelectorAll('.dots i.on, .dots i.done').length).toBe(2);
    expect(el.querySelector('.dots')?.textContent).toContain('Design');
  });

  it('solo_mode_shows_description_done_when_and_start', () => {
    const { el } = render({ ticket: base(), mode: 'solo' });
    expect(el.textContent).toContain('Description');
    expect(el.textContent).toContain('Done when');
    expect(btn(el, 'Start')).not.toBeNull();
    expect(btn(el, 'Plan with Claude')).not.toBeNull();
    expect(el.querySelector('.meta')?.textContent).toContain('Backlog');
  });

  it('solo_edit_title_emits_on_blur_only_when_changed', () => {
    const { f, el, c } = render({ ticket: base(), mode: 'solo' });
    const edits: unknown[] = [];
    c.edit.subscribe((e) => edits.push(e));
    el.querySelector<HTMLElement>('.ttl')!.click();
    f.detectChanges();
    let ta = el.querySelector<HTMLTextAreaElement>('textarea.ttl')!;
    ta.dispatchEvent(new Event('blur'));
    f.detectChanges();
    expect(edits).toEqual([]);
    el.querySelector<HTMLElement>('.ttl')!.click();
    f.detectChanges();
    ta = el.querySelector<HTMLTextAreaElement>('textarea.ttl')!;
    ta.value = 'Invite new users';
    ta.dispatchEvent(new Event('input'));
    ta.dispatchEvent(new Event('blur'));
    expect(edits).toEqual([{ field: 'title', value: 'Invite new users' }]);
  });

  it('proposed_ticket_meta_reads_Draft', () => {
    expect(render({ ticket: base({ proposed: true }), mode: 'solo' }).el.querySelector('.meta')?.textContent).toContain('Draft');
  });

  it('menu_offers_mark_ready_only_for_proposed', () => {
    const open = (t: TicketDto) => {
      const { f, el } = render({ ticket: t, mode: 'solo' });
      el.querySelector<HTMLButtonElement>('button.more')!.click();
      f.detectChanges();
      return el;
    };
    expect(btn(open(base({ proposed: true })), 'Mark ready')).not.toBeNull();
    const plain = open(base());
    expect(btn(plain, 'Mark ready')).toBeNull();
    expect(btn(plain, 'Delete')).not.toBeNull();
  });

  it('plan mode is read-only (no edit on title click)', () => {
    const { f, el } = render({ ticket: base({ planStage: 'design', design: 'D' }), mode: 'plan' });
    el.querySelector<HTMLElement>('.ttl')!.click();
    f.detectChanges();
    expect(el.querySelector('textarea')).toBeNull();
  });
});
