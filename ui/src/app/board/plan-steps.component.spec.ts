import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { HmuxApi, PlanChangeDto, PlanStepDto, TicketDto } from '../api.service';
import { PlanStepsComponent } from './plan-steps.component';

const step = (n: number, over: Partial<PlanStepDto> = {}): PlanStepDto => ({
  n, title: `Step ${n}`, files: [], newFiles: [], change: '', check: '', sub: null, status: 'todo', note: '', ...over,
});

@Component({
  imports: [PlanStepsComponent],
  template: `<hmx-plan-steps [workspaceId]="'w1'" [steps]="steps()" [subtasks]="subs()" [change]="change()" [mode]="mode()" (approveChange)="approved = approved + 1" (reply)="replied = replied + 1" />`,
})
class Host {
  steps = signal<PlanStepDto[]>([]);
  subs = signal<TicketDto[]>([]);
  change = signal<PlanChangeDto | null>(null);
  mode = signal<'review' | 'building'>('review');
  approved = 0;
  replied = 0;
}

function setup(init: (h: Host) => void) {
  const f = TestBed.createComponent(Host);
  init(f.componentInstance);
  f.detectChanges();
  return { f, el: f.nativeElement as HTMLElement };
}

describe('PlanStepsComponent', () => {
  beforeEach(() => TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] }));

  it('groups_steps_by_subtask', () => {
    const { el } = setup((h) => {
      h.subs.set([{ id: 85, title: 'Runner' }, { id: 86, title: 'Palette' }] as TicketDto[]);
      h.steps.set([step(1, { sub: 85 }), step(2, { sub: 85 }), step(3, { sub: 86 })]);
    });
    const heads = Array.from(el.querySelectorAll('.hmx-plan-sub')).map((e) => e.textContent!.trim());
    expect(heads).toEqual(['T-85 · Runner', 'T-86 · Palette']);
    expect(el.querySelectorAll('.hmx-plan-step').length).toBe(3);
    expect(el.querySelectorAll('ol')[0].querySelectorAll('li').length).toBe(2);
  });

  it('heads a sub-task’s steps with its T-<epic>.<n> label', () => {
    const { el } = setup((h) => {
      h.subs.set([{ id: 85, title: 'Runner', parentId: 80, subtaskIndex: 1 }] as TicketDto[]);
      h.steps.set([step(1, { sub: 85 })]);
    });
    expect(el.querySelector('.hmx-plan-sub')!.textContent!.trim()).toBe('T-80.1 · Runner');
  });

  it('marks_new_files', () => {
    const { el } = setup((h) => h.steps.set([step(1, { files: ['pty.rs', 'run.rs'], newFiles: ['run.rs'], check: 'cargo test' })]));
    const chips = Array.from(el.querySelectorAll('.hmx-plan-file')).map((e) => e.textContent!.trim());
    expect(chips).toEqual(['pty.rs', 'run.rs · new']);
    expect(el.querySelector('.hmx-plan-chk')!.textContent).toContain('cargo test');
  });

  it('building_counts_done_steps', () => {
    const { el } = setup((h) => {
      h.mode.set('building');
      h.steps.set([step(1, { status: 'done' }), step(2, { status: 'done' }), step(3)]);
    });
    expect(el.querySelector('.hmx-plan-progress')!.textContent).toContain('2 / 3');
    expect(el.querySelectorAll('.hmx-plan-step.done').length).toBe(2);
    expect(el.querySelector('.hmx-plan-step.cur')!.textContent).toContain('Step 3');
    expect((el.querySelector('.hmx-plan-bar i') as HTMLElement).style.width).toBe('66.6667%');
  });

  it('shows_change_card_and_emits_approve', () => {
    const { f, el } = setup((h) => {
      h.mode.set('building');
      h.steps.set([step(3, { files: ['tabs.rs'] })]);
      h.change.set({ n: 3, reason: 'Tabs live in workspace.rs', after: step(3, { files: ['workspace.rs', 'tabs.rs'], newFiles: ['workspace.rs'] }) });
    });
    expect(el.querySelector('.hmx-plan-change')!.textContent).toContain('Plan change for step 3');
    expect(el.querySelector('.hmx-plan-diff .del')!.textContent).toContain('tabs.rs');
    expect(el.querySelector('.hmx-plan-diff')!.textContent).toContain('workspace.rs · new');
    const btn = (l: string) => Array.from(el.querySelectorAll('button')).find((b) => b.textContent!.trim() === l)!;
    btn('Approve change').click();
    btn('Reply').click();
    expect(f.componentInstance.approved).toBe(1);
    expect(f.componentInstance.replied).toBe(1);
  });

  it('change_card_shows_every_changed_field_old_to_new', () => {
    const { el } = setup((h) => {
      h.mode.set('building');
      h.steps.set([step(2, { title: 'Wire it', change: 'add a field', check: 'cargo test', files: ['a.rs'] })]);
      h.change.set({ n: 2, reason: 'r', after: step(2, { title: 'Wire it up', change: 'add two fields', check: 'cargo test -p x', files: ['a.rs'] }) });
    });
    const t = el.querySelector('.hmx-plan-diff')!.textContent!;
    for (const want of ['title: Wire it', 'title: Wire it up', 'change: add a field', 'change: add two fields', 'check: cargo test', 'check: cargo test -p x']) {
      expect(t).toContain(want);
    }
    expect(t).not.toContain('files:');
    expect(el.querySelectorAll('.hmx-plan-diff .del').length).toBe(3);
  });

  it('puts each sub-task\u2019s model line under its heading, only while reviewing', () => {
    const modelPick = (reason: string) => ({ tier: 'base', by: 'planner', reason, base: 'claude-sonnet-5-5', stronger: 'claude-opus-5-5' });
    const init = (h: Host) => {
      h.steps.set([step(1, { sub: 71 }), step(2, { sub: 72 })]);
      h.subs.set([
        { id: 71, title: 'One', modelPick: modelPick('First.') },
        { id: 72, title: 'Two', modelPick: modelPick('Second.') },
      ] as unknown as TicketDto[]);
    };
    const { f, el } = setup(init);
    const order = [...el.querySelectorAll('.hmx-plan-sub, hmx-model-pick, ol')].map((n) => (n.tagName === 'HMX-MODEL-PICK' ? n.querySelector('.why')!.textContent!.trim() : n.tagName));
    expect(order).toEqual(['DIV', 'First.', 'OL', 'DIV', 'Second.', 'OL']);
    f.componentInstance.mode.set('building');
    f.detectChanges();
    expect(el.querySelector('hmx-model-pick')).toBeNull();
  });
});
