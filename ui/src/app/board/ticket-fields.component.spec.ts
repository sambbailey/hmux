import { TestBed } from '@angular/core/testing';
import { HmuxApi, PlanStepDto, TicketDto, WorkspaceDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { TicketFieldsComponent } from './ticket-fields.component';

const step = { n: 1, title: 'Add a timer', files: ['a.ts'], newFiles: [], change: '', check: '', sub: null, status: 'todo', note: '' } as unknown as PlanStepDto;
const dto = (over: Partial<TicketDto> = {}): TicketDto => ({ id: 7, title: 'T', design: '', plan: [], ...over }) as TicketDto;

describe('TicketFieldsComponent', () => {
  const api = { openUrl: vi.fn(async () => {}), imagePreview: vi.fn(async () => ''), savePastedImage: vi.fn(async () => '/pasted.png'), pickImages: vi.fn(async () => []) };

  function setup(inputs: Record<string, unknown> = {}) {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const f = TestBed.createComponent(TicketFieldsComponent);
    const all = { workspaceId: 'w1', text: { title: '', description: '', acceptance: '' }, screenshots: [], naming: false, ticket: null, subtasks: [], ...inputs };
    for (const [k, v] of Object.entries(all)) f.componentRef.setInput(k, v);
    const changed = vi.fn();
    const focused = vi.fn();
    const shots = vi.fn();
    f.componentInstance.changed.subscribe(changed);
    f.componentInstance.focused.subscribe(focused);
    f.componentInstance.screenshotsChange.subscribe(shots);
    document.body.appendChild(f.nativeElement);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const field = (label: string) => el.querySelector(`textarea[aria-label="${label}"]`) as HTMLTextAreaElement;
    return { f, el, field, changed, focused, shots };
  }
  afterEach(() => document.body.replaceChildren());

  const enter = (over: KeyboardEventInit = {}) => new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true, ...over });

  it('is three always-editable fields', () => {
    const { el, field } = setup();
    expect(el.querySelectorAll('textarea').length).toBe(3);
    expect(field('Title').placeholder).toBe('What needs to happen?');
    expect(field('Detail').placeholder).toBe('Add detail or paste a screenshot');
    expect(field('Done when').placeholder).toBe('How will you know it works?');
  });

  it('says what changed, and which field has the caret', () => {
    const { field, changed, focused } = setup();
    field('Detail').focus();
    expect(focused).toHaveBeenLastCalledWith('description');
    field('Detail').value = 'x';
    field('Detail').dispatchEvent(new Event('input'));
    expect(changed).toHaveBeenCalledExactlyOnceWith({ field: 'description', value: 'x' });
    field('Detail').blur();
    expect(focused).toHaveBeenLastCalledWith(null);
  });

  it('reads Naming… until Claude names it', () => {
    const { field } = setup({ naming: true, text: { title: 'Let me snooze', description: '', acceptance: '' } });
    expect(field('Title').value).toBe('');
    expect(field('Title').placeholder).toBe('Naming…');
  });

  it('shows Design and Plan only once they are written', () => {
    const { f, el } = setup({ ticket: dto() });
    const heads = () => [...el.querySelectorAll('h2')].map((h) => h.textContent);
    expect(heads()).toEqual(['Done when']);
    f.componentRef.setInput('ticket', dto({ design: 'Use a **timer**' }));
    f.detectChanges();
    expect(heads()).toEqual(['Done when', 'Design']);
    expect(el.querySelector('strong')?.textContent).toBe('timer');
    f.componentRef.setInput('ticket', dto({ design: 'd', plan: [step] }));
    f.detectChanges();
    expect(heads()).toEqual(['Done when', 'Design', 'Plan']);
    expect(el.textContent).toContain('Add a timer');
  });

  const modelPick = { tier: 'base', by: 'planner', reason: 'Small.', base: 'claude-sonnet-5-5', stronger: 'claude-opus-5-5' } as const;

  it('puts the model line between the Plan heading and the first step', () => {
    const { el } = setup({ ticket: dto({ plan: [step], modelPick }) });
    const plan = [...el.querySelectorAll('section')].find((s) => s.querySelector('h2')?.textContent === 'Plan')!;
    expect([...plan.children].map((c) => c.tagName)).toEqual(['H2', 'HMX-MODEL-PICK', 'HMX-PLAN-STEPS']);
    expect(plan.querySelector('hmx-model-pick')!.textContent).toContain('Small.');
  });

  it('a split ticket has no line of its own', () => {
    const { el } = setup({ ticket: dto({ kind: 'epic', plan: [step], modelPick: null }) });
    expect(el.querySelector('hmx-model-pick .why')).toBeNull();
  });

  it('a link in the design opens in the browser', () => {
    const { el } = setup({ ticket: dto({ design: '[site](https://example.com/)' }) });
    const e = new MouseEvent('click', { bubbles: true, cancelable: true });
    el.querySelector('.md a')!.dispatchEvent(e);
    expect(e.defaultPrevented).toBe(true);
    expect(api.openUrl).toHaveBeenCalledWith('https://example.com/');
  });

  it('opens the mock from the Design section', () => {
    const { f, el } = setup({ ticket: dto({ design: 'd' }) });
    const link = () => [...el.querySelectorAll('button')].find((b) => b.textContent === 'Open mock');
    expect(link()).toBeUndefined();
    const open = vi.fn();
    f.componentInstance.openMock.subscribe(open);
    f.componentRef.setInput('ticket', dto({ design: 'd', mockPath: '/m.html' }));
    f.detectChanges();
    link()!.click();
    expect(open).toHaveBeenCalled();
  });

  it('↵ in the title goes to the detail without a new line', () => {
    const { field } = setup({ text: { title: 'Snooze', description: 'd', acceptance: '' } });
    field('Title').focus();
    const e = enter();
    field('Title').dispatchEvent(e);
    expect(e.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(field('Detail'));
  });

  it('↵ that confirms a word, or ⌘↵, stays put', () => {
    const { field } = setup();
    field('Title').focus();
    for (const over of [{ isComposing: true }, { metaKey: true }]) {
      const e = enter(over);
      field('Title').dispatchEvent(e);
      expect(e.defaultPrevented).toBe(false);
      expect(document.activeElement).toBe(field('Title'));
    }
  });

  it('a pasted two-line title becomes one line', () => {
    const { field, changed } = setup();
    field('Title').value = 'Snooze\n a toast';
    field('Title').dispatchEvent(new Event('input'));
    expect(changed).toHaveBeenCalledExactlyOnceWith({ field: 'title', value: 'Snooze a toast' });
    expect(field('Title').value).toBe('Snooze a toast');
  });

  it('an image pasted in the detail becomes a screenshot', async () => {
    const { field, shots } = setup();
    const file = new File(['x'], 'a.png', { type: 'image/png' });
    const e = new Event('paste', { bubbles: true, cancelable: true });
    Object.assign(e, { clipboardData: { items: [{ kind: 'file', type: 'image/png', getAsFile: () => file }] } });
    field('Detail').dispatchEvent(e);
    await vi.waitFor(() => expect(shots).toHaveBeenCalledExactlyOnceWith(['/pasted.png']));
    expect(api.savePastedImage).toHaveBeenCalledWith('eA==', 'image/png', { workspaceId: 'w1' });
  });

  it("an image picked for a remote's ticket is copied to its machine", async () => {
    const { f, el, shots } = setup({ screenshots: ['/far/a.png'] });
    TestBed.inject(WorkspaceStore).workspaces.set([{ id: 'w1', connectionId: 'r1', agents: [] } as unknown as WorkspaceDto]);
    await f.whenStable();
    api.savePastedImage.mockClear();
    api.pickImages.mockResolvedValueOnce(['/Users/me/shot.png'] as never);
    api.imagePreview.mockResolvedValueOnce('data:image/png;base64,eA==');
    (el.querySelector('.shot-add') as HTMLElement).click();
    await vi.waitFor(() => expect(shots).toHaveBeenCalledExactlyOnceWith(['/far/a.png', '/pasted.png']));
    expect(api.imagePreview).toHaveBeenCalledWith('/Users/me/shot.png');
    expect(api.savePastedImage).toHaveBeenCalledExactlyOnceWith('eA==', 'image/png', { workspaceId: 'w1' });
  });

  it('shows the screenshot strip only with something in it', () => {
    const { f, el } = setup();
    const strip = () => el.querySelector('hmx-screenshot-strip') as HTMLElement;
    expect(strip().hidden).toBe(true);
    f.componentRef.setInput('screenshots', ['/a.png']);
    f.detectChanges();
    expect(strip().hidden).toBe(false);
  });

  it('focusTitle puts the caret at the end of the title', () => {
    const { f, field } = setup({ text: { title: 'Snooze', description: '', acceptance: '' } });
    f.componentInstance.focusTitle();
    expect(document.activeElement).toBe(field('Title'));
    expect(field('Title').selectionStart).toBe(6);
  });
});
