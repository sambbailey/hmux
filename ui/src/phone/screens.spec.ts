import { signal } from '@angular/core';
import { ComponentFixture, TestBed } from '@angular/core/testing';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { RemoteDto, RemotesService } from '../app/remotes.service';
import { PhoneComponent } from './phone.component';
import { ASK_PICTURE } from '../app/board/ask-designs.component';
import { OpenQuestion, Reply } from '../app/open-question';
import { Machine, QuestionsService, Waiting } from './questions.service';

const invoke = vi.hoisted(() => vi.fn(async (..._a: unknown[]): Promise<unknown> => 'ssh-ed25519 AAAA hmux-iphone'));
vi.mock('@tauri-apps/api/core', () => ({ invoke, Channel: class {} }));
const heard = vi.hoisted(() => new Map<string, () => void>());
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async (e: string, cb: () => void) => (heard.set(e, cb), () => {})) }));

const mac: Machine = { id: 'mac', name: 'MacBook', up: true, lastSeen: 1, error: null, trouble: null };
const base = { askedMs: 0, workspaceId: 'w', workspaceName: 'hmux' };
const typed: OpenQuestion = { ...base, key: 't', from: 'T-87', kind: 'ticket', question: 'Which day?', detail: 'Long story', file: 'docs/a.md', approval: false, planChange: false };
const approval: OpenQuestion = { ...base, key: 'a', from: 'T-91', kind: 'ticket', question: 'Like this?', detail: null, file: null, approval: true, planChange: false };
const choice: OpenQuestion = {
  ...base, key: 'c', from: 'Claude', kind: 'question', message: 'Keep it?',
  fields: [
    { key: 'k', kind: 'single', title: 'Keep', options: [{ value: 'yes', title: 'Keep it' }, { value: 'no', title: 'Remove it', description: 'Unused' }] },
    { key: 'k_other', kind: 'text', title: 'Other' },
  ],
};
const several: OpenQuestion = {
  ...base, key: 's', from: 'Claude', kind: 'question', message: 'Two things',
  fields: [
    { key: 'one', kind: 'single', title: 'One', options: [{ value: '1', title: 'First' }] },
    { key: 'two', kind: 'multi', title: 'Two', options: [{ value: 'a', title: 'A' }, { value: 'b', title: 'B' }] },
  ],
};
const permission: OpenQuestion = {
  ...base, key: 'p', from: 'Claude', kind: 'permission', title: 'Run npm test',
  options: [
    { id: 'always', label: 'Always allow', kind: 'allow_always' },
    { id: 'once', label: 'Allow', kind: 'allow_once' },
    { id: 'no', label: 'Reject', kind: 'reject_once' },
  ],
};

describe('hmux on the iPhone', () => {
  const designs: OpenQuestion = {
    ...base, key: 'd', from: 'T-99', kind: 'ticket', ticketId: 99, question: 'Which layout?', detail: null, file: null, approval: false, planChange: false,
    options: [{ name: 'Cards', line: 'Side by side', picture: 'a.png' }, { name: 'List', line: 'One per row', picture: 'b.png' }],
  };

  it('shows a question’s designs from the machine that asks, and Pick answers with the name', async () => {
    waiting.set([{ machine: mac, q: designs }]);
    await show();
    expect(el.querySelector('hmx-ph-list .k')!.textContent).toBe('2 designs');
    el.querySelector<HTMLButtonElement>('hmx-ph-list .ph-row')!.click();
    await fx.whenStable();
    expect(picture).toHaveBeenCalledWith({ connectionId: 'mac', workspaceId: 'w', id: 99 }, 'a.png');
    expect(el.querySelectorAll('.hmx-ask-pic img').length).toBe(2);
    expect(el.querySelector('textarea')!.placeholder).toBe('Or type an answer');
    expect(el.querySelector('.ph-foot')).toBeNull();
    el.querySelectorAll<HTMLButtonElement>('.hmx-ask-option .pick')[1].click();
    expect(sent).toEqual([{ type: 'text', text: 'List' }]);
  });

  const machines = signal<Machine[]>([]);
  const waiting = signal<Waiting[]>([]);
  const remotes = signal<RemoteDto[]>([]);
  let sent: Reply[];
  let result: () => Promise<'answered' | 'gone' | 'unknown'>;
  let links: { remotes: typeof remotes; init: () => Promise<void>; add: ReturnType<typeof vi.fn>; update: ReturnType<typeof vi.fn>; remove: ReturnType<typeof vi.fn>; connect: ReturnType<typeof vi.fn> };
  const picture = vi.fn(async (_from: unknown, file: string) => `data:image/png;base64,${file}`);
  let fx: ComponentFixture<PhoneComponent>;
  let el: HTMLElement;

  beforeEach(() => {
    sent = [];
    result = async () => 'answered';
    machines.set([mac]);
    waiting.set([typed, approval, choice, several, permission].map((q) => ({ machine: mac, q })));
    remotes.set([{ id: 'mac', name: 'MacBook', sshHost: '10.0.0.2', sshUser: 'me', daemonPort: 47600 }]);
    links = { remotes, init: async () => {}, add: vi.fn(async () => {}), update: vi.fn(async () => {}), remove: vi.fn(async () => remotes.set([])), connect: vi.fn(async () => {}) };
    TestBed.configureTestingModule({
      providers: [
        { provide: RemotesService, useValue: links },
        { provide: ASK_PICTURE, useValue: picture },
        {
          provide: QuestionsService,
          useValue: { machines, waiting, now: signal(7_800_000), refresh: vi.fn(async () => {}), answer: (_w: Waiting, r: Reply) => (sent.push(r), result()) },
        },
      ],
    });
  });

  async function show(): Promise<void> {
    fx = TestBed.createComponent(PhoneComponent);
    el = fx.nativeElement;
    await fx.whenStable();
  }
  /** Opens the first question and types into it. */
  async function typeAnswer(value: string): Promise<void> {
    await show();
    el.querySelector<HTMLButtonElement>('hmx-ph-list .ph-row')?.click();
    await fx.whenStable();
    const box = el.querySelector<HTMLTextAreaElement>('hmx-ph-question textarea')!;
    box.value = value;
    box.dispatchEvent(new Event('input'));
    await fx.whenStable();
  }

  it('a tapped alert goes back to the list', async () => {
    await typeAnswer('');
    heard.get('alert-tapped')!();
    await fx.whenStable();
    expect(el.querySelector('hmx-ph-list')).toBeTruthy();
  });

  it('a tapped alert does not throw away what was typed', async () => {
    await typeAnswer('Tuesday');
    heard.get('alert-tapped')!();
    await fx.whenStable();
    expect(el.querySelector<HTMLTextAreaElement>('hmx-ph-question textarea')!.value).toBe('Tuesday');
  });

  const text = () => el.textContent!.replace(/\s+/g, ' ');
  const label = (b: Element) => b.getAttribute('aria-label') ?? b.textContent!.trim();
  const button = (name: string) => {
    const all = [...el.querySelectorAll('button')];
    return all.find((b) => label(b) === name) ?? all.find((b) => label(b).startsWith(name));
  };
  async function tap(name: string): Promise<void> {
    const b = button(name);
    if (!b) throw new Error(`no button ${name} in: ${text()}`);
    b.click();
    await fx.whenStable();
  }
  async function type(value: string, at = 0): Promise<void> {
    const f = el.querySelectorAll<HTMLInputElement>('.ph-f')[at];
    f.value = value;
    f.dispatchEvent(new Event('input'));
    await fx.whenStable();
  }
  async function open(q: OpenQuestion): Promise<void> {
    await show();
    [...el.querySelectorAll<HTMLButtonElement>('.ph-row')].find((r) => r.textContent!.includes(q.kind === 'ticket' ? q.question : q.kind === 'question' ? q.message : q.title))!.click();
    await fx.whenStable();
  }
  const onList = () => !!el.querySelector('hmx-ph-list');

  it('lists what waits, and names the machine only when there are several', async () => {
    await show();
    expect(text()).toContain('Needs you5');
    expect(text()).toContain('T-87hmux2h 10m');
    expect(text()).toContain('Which day?Type an answer');
    expect(text()).toContain('Like this?Approve or request changes');
    expect(text()).toContain('Keep it?2 choices');
    expect(text()).toContain('Run npm testAsks for permission');
    expect(text()).not.toContain('on MacBook');
    machines.set([mac, { ...mac, id: 'box', name: 'server' }]);
    await fx.whenStable();
    expect(text()).toContain('hmux on MacBook');
  });

  it('says why a question is a must ask', async () => {
    const q: OpenQuestion = { ...typed, mustAsk: 'Interrupts you' } as OpenQuestion;
    waiting.set([{ machine: mac, q }]);
    await open(q);
    expect(text()).toContain('Must ask · Interrupts you');
  });

  it('says nothing of must ask without a reason', async () => {
    await open(typed);
    expect(text()).not.toContain('Must ask');
  });

  const plan: OpenQuestion = {
    ...base, key: 'ready:w:5:ab', from: 'T-5', kind: 'ticket', ticketId: 5, ticketTitle: 'Stop dead services', question: 'A reviewer raised this ticket, so it waits for you.',
    detail: 'Stop dead services\n\nAdd a Stop row.\n\nSteps\n1. Add the row', file: null, approval: true, planChange: true, planApproval: true,
  };
  const planning: OpenQuestion = {
    ...base, key: 'plan:w:6:4', from: 'T-6', kind: 'question', message: 'Where is the log kept?', ticketId: 6, ticketTitle: 'Keep a log', mustAsk: 'Costs money',
    fields: [
      { key: 'q0', kind: 'single', title: null, description: 'Why it matters.', options: [{ value: '0', title: 'SQLite (recommended)', description: 'One file.' }, { value: '1', title: 'JSON' }] },
      { key: 'own0', kind: 'text', title: 'Other' },
    ],
  };

  it('names a plan to approve by its ticket, with why it waits and the plan folded out', async () => {
    waiting.set([{ machine: mac, q: plan }]);
    await show();
    expect(text()).toContain('Stop dead servicesApprove or request changes');
    el.querySelector<HTMLButtonElement>('.ph-row')!.click();
    await fx.whenStable();
    expect(el.querySelector('.ph-big')!.textContent).toBe('Stop dead services');
    expect(el.querySelector('.ph-sub')!.textContent).toBe('A reviewer raised this ticket, so it waits for you.');
    const details = el.querySelector<HTMLDetailsElement>('details.ph-more')!;
    expect(details.open).toBe(true);
    expect(details.textContent).toContain('1. Add the row');
    expect(details.textContent).not.toContain('Stop dead services');
    await tap('Approve');
    expect(sent).toEqual([{ type: 'approve' }]);
  });

  it('answers a planner’s question by its choice, and says why it must be asked', async () => {
    waiting.set([{ machine: mac, q: planning }]);
    await show();
    el.querySelector<HTMLButtonElement>('.ph-row')!.click();
    await fx.whenStable();
    expect(text()).toContain('Must ask · Costs money');
    await tap('SQLite (recommended)');
    await tap('Answer');
    expect(sent).toEqual([{ type: 'fields', content: { q0: '0' } }]);
  });

  it('sends a typed answer and returns to the list', async () => {
    await open(typed);
    expect(text()).toContain('Long story');
    expect(text()).toContain('docs/a.mdOpen it on your Mac.');
    expect(button('Answer')!.disabled).toBe(true);
    await type(' Monday ');
    await tap('Answer');
    expect(sent).toEqual([{ type: 'text', text: 'Monday' }]);
    expect(onList()).toBe(true);
  });

  it('approves, or asks for changes', async () => {
    await open(approval);
    await tap('Request changes');
    await type('bigger');
    await tap('Send');
    [...el.querySelectorAll<HTMLButtonElement>('.ph-row')][1].click();
    await fx.whenStable();
    await tap('Approve');
    expect(sent).toEqual([{ type: 'changes', text: 'bigger' }, { type: 'approve' }]);
  });

  it('answers with a choice, or with Other in its place', async () => {
    await open(choice);
    expect(button('Answer')!.disabled).toBe(true);
    await tap('Remove it');
    await tap('Other…');
    expect(button('Remove it')!.getAttribute('aria-checked')).toBe('false');
    await type('Hide it');
    await tap('Answer');
    expect(sent).toEqual([{ type: 'fields', content: { k_other: 'Hide it' } }]);
  });

  it('does not say nothing was sent when that is not known', async () => {
    result = async () => 'unknown';
    await open(approval);
    await tap('Approve');
    expect(text()).toContain('Could not tell if MacBook got it. Check again once it is connected.');
    waiting.set([]);
    await fx.whenStable();
    expect(text()).toContain('No longer waiting for you');
    expect(text()).toContain('Your answer probably arrived.');
    expect(text()).not.toContain('Nothing was sent');
  });

  it('shows what a plan change changes without a tap', async () => {
    const change: OpenQuestion = { ...approval, key: 'pc', question: 'Plan change', detail: 'Was: old', planChange: true };
    waiting.set([{ machine: mac, q: change }]);
    await open(change);
    expect(el.querySelector('details')!.open).toBe(true);
  });

  it('goes to the box that Other or Request changes opens', async () => {
    await open(choice);
    await tap('Other…');
    expect(document.activeElement).toBe(el.querySelector('.ph-f'));
    await tap('Back');
    await open(approval);
    await tap('Request changes');
    expect(document.activeElement).toBe(el.querySelector('.ph-f'));
  });

  it('forgets what was typed under Other once a choice is made', async () => {
    await open(choice);
    await tap('Other…');
    await type('Hide it');
    await tap('Keep it');
    expect(el.querySelector('.ph-f')).toBeNull();
    await tap('Answer');
    expect(sent).toEqual([{ type: 'fields', content: { k: 'yes' } }]);
  });

  it('steps through several questions', async () => {
    await open(several);
    expect(text()).toContain('1 of 2');
    expect(button('Answer')).toBeUndefined();
    await tap('First');
    await tap('Next');
    await tap('A');
    await tap('B');
    await tap('Answer');
    expect(sent).toEqual([{ type: 'fields', content: { one: '1', two: ['a', 'b'] } }]);
  });

  it('skips a question', async () => {
    await open(choice);
    await tap('Skip question');
    expect(sent).toEqual([{ type: 'skip' }]);
  });

  it("offers a permission's own options, allow once first in weight, and no Skip", async () => {
    await open(permission);
    expect([...el.querySelectorAll('.ph-foot button')].map((b) => b.textContent!.trim())).toEqual(['Always allow', 'Allow', 'Reject']);
    expect(el.querySelector('.ph-b.p')!.textContent!.trim()).toBe('Allow');
    await tap('Reject');
    expect(sent).toEqual([{ type: 'option', optionId: 'no' }]);
  });

  it('keeps the text and says why when it was not sent', async () => {
    result = () => Promise.reject('It was not sent. Try again.');
    await open(typed);
    await type('Monday');
    await tap('Answer');
    expect(el.querySelector('[role=alert]')!.textContent).toBe('It was not sent. Try again.');
    expect(el.querySelector<HTMLTextAreaElement>('.ph-f')!.value).toBe('Monday');
    expect(button('Answer')!.disabled).toBe(false);
  });

  it('sends once however often it is tapped', async () => {
    let finish!: (r: 'answered') => void;
    result = () => new Promise((r) => (finish = r));
    await open(approval);
    const b = button('Approve')!;
    b.click();
    b.click();
    await fx.whenStable();
    expect(b.disabled).toBe(true);
    finish('answered');
    await fx.whenStable();
    expect(sent.length).toBe(1);
  });

  it('says so when the question is answered elsewhere while it is open', async () => {
    await open(typed);
    await type('Mon');
    waiting.update((l) => l.filter((w) => w.q.key !== 't'));
    await fx.whenStable();
    expect(text()).toContain('No longer waiting for you');
    expect(button('Answer')).toBeUndefined();
    await tap('Back');
    expect(onList()).toBe(true);
    expect(sent).toEqual([]);
  });

  it('says so when the answer came too late', async () => {
    result = async () => 'gone';
    await open(approval);
    await tap('Approve');
    expect(text()).toContain('No longer waiting for you');
  });

  it('dims a machine that is away, says why, and tries again', async () => {
    const away = { ...mac, up: false, error: 'x', trouble: 'It did not answer.' };
    machines.set([away]);
    waiting.set([{ machine: away, q: typed }]);
    await show();
    expect(text()).toContain("Can't reach MacBook");
    expect(text()).toContain('It did not answer. Last seen');
    expect(el.querySelector<HTMLButtonElement>('.ph-row')!.disabled).toBe(true);
    await tap('Try again');
    expect(links.connect).toHaveBeenCalledWith('mac');
  });

  it('says nothing needs you only once every machine has said so', async () => {
    waiting.set([]);
    machines.set([mac, { ...mac, id: 'box', up: false }]);
    await show();
    expect(text()).toContain('Connecting…');
    machines.set([mac, { ...mac, id: 'box' }]);
    await fx.whenStable();
    expect(text()).toContain('Nothing needs you2 machines connected');
  });

  it('opens on the form when there is no machine yet, and adds one', async () => {
    remotes.set([]);
    machines.set([]);
    await show();
    expect(text()).toContain('Add remote');
    await type('10.0.0.2:47601');
    await type('tok', 1);
    await tap('Add');
    expect(text()).toContain('Write it as user@address:port.');
    await type('me@10.0.0.2:47601');
    expect(el.querySelector('.ph-pre')!.textContent).toBe('restrict,port-forwarding,permitopen="127.0.0.1:47601" ssh-ed25519 AAAA hmux-iphone');
    await tap('Add');
    expect(links.add).toHaveBeenCalledWith({ name: '10.0.0.2', sshHost: '10.0.0.2', sshUser: 'me', daemonPort: 47601 }, 'tok');
  });

  it('edits a machine without its token, and asks before removing it', async () => {
    await show();
    await tap('Remotes');
    expect(text()).toContain('MacBookConnected');
    [...el.querySelectorAll<HTMLButtonElement>('.ph-row')][0].click();
    await fx.whenStable();
    await type('Mac', 2);
    await tap('Save');
    expect(links.update).toHaveBeenCalledWith('mac', { name: 'Mac', sshHost: '10.0.0.2', sshUser: 'me', daemonPort: 47600 }, undefined);
    [...el.querySelectorAll<HTMLButtonElement>('.ph-row')][0].click();
    await fx.whenStable();
    await tap('Remove');
    expect(links.remove).not.toHaveBeenCalled();
    [...el.querySelectorAll<HTMLButtonElement>('hmx-confirm-dialog button')].find((b) => b.textContent!.trim() === 'Remove')!.click();
    await fx.whenStable();
    expect(links.remove).toHaveBeenCalledWith('mac');
    expect(text()).toContain('Add remote');
  });
});
