import { vi } from 'vitest';
import { TestBed } from '@angular/core/testing';
import { AgentDto, HmuxApi, WorkspaceDto } from '../api.service';
import { OpenQuestion, Reply } from '../open-question';
import { NeedCardComponent } from './need-card.component';
import { Asked } from './questions';
import { NeedCard } from './sidebar-model';
import { openTicket } from './testing';

const NOW = 10_000_000;
const agent = (id: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name: id, status: 'needs_you', kind: 'acp', ...over });
const ws: WorkspaceDto = { id: 'hmux', name: 'hmux', path: '/hmux', agents: [agent('Panes'), agent('sub', { name: 'tests', parentId: 'Panes' })], groups: [] };
const asked = (over: object): Asked => ({ connection: 'local', q: { key: 'k1', askedMs: NOW, workspaceId: 'hmux', workspaceName: 'hmux', from: 'Panes', agentId: 'Panes', ...over } as OpenQuestion });
const permission = (over: object = {}) => asked({ kind: 'permission', title: 'Bash ls', options: [{ id: 'yes', label: 'Allow', kind: 'allow_once' }, { id: 'no', label: 'Reject', kind: 'reject_once' }], ...over });
const choice = (fields: number) => asked({
  kind: 'question', message: 'Which one?',
  fields: [...Array.from({ length: fields }, (_, i) => ({ key: `q${i}`, title: 'Which', kind: 'single', options: [{ value: 'a', title: 'First' }] })), { key: 'o', title: 'Other', kind: 'text' }],
});
const ticketQ = (over: object = {}) => asked({ kind: 'ticket', from: 'T-87', ticketId: 87, ticketTitle: 'Find bar', question: 'Ship it?', detail: null, file: null, approval: true, planChange: false, ...over });
const card = (ask: NeedCard['ask'], over: Partial<NeedCard> = {}): NeedCard => ({ key: 'k', ws, agent: ws.agents[0], ticket: null, title: 'Panes', sinceMs: NOW - 240_000, ask, ...over });
const question = (a: Asked, more = 0, over: Partial<NeedCard> = {}) => card({ kind: 'question', asked: a, more }, over);
const merge = (over: object = {}) => card({ kind: 'merge' }, { title: 'Keep history', ticket: { connection: 'local', t: openTicket({ id: 95, waitsForOwner: true, reviewVerdict: 'pass', baseBranch: 'master', diffStat: [7, 214, 38], ...over }) } });

describe('NeedCardComponent', () => {
  it('a question with designs shows them on the card, and Pick answers with the name', async () => {
    const ticketAskPicture = vi.fn(async (_w: string, _id: number, f: string) => `data:image/png;base64,${f}`);
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { ticketAskPicture } }] });
    const options = [{ name: 'Cards', line: 'Side by side', picture: 'a.png' }, { name: 'List', line: 'One per row', picture: 'b.png' }];
    const { f, el, out } = render(question(ticketQ({ approval: false, options })));
    await f.whenStable();
    f.detectChanges();
    expect(ticketAskPicture).toHaveBeenCalledWith('hmux', 87, 'b.png');
    expect([...el.querySelectorAll('.hmx-ask-pic img')].map((i) => i.getAttribute('src'))).toEqual(['data:image/png;base64,a.png', 'data:image/png;base64,b.png']);
    expect(el.textContent).toContain('One per row');
    el.querySelectorAll<HTMLButtonElement>('.hmx-ask-option .pick')[1].click();
    expect(out).toEqual([{ type: 'text', text: 'List' }]);
  });

  it('says why a question is a must ask', () => {
    const { el } = render(question(ticketQ({ mustAsk: 'Interrupts you' })));
    expect(el.querySelector('.must')!.textContent!.trim()).toBe('Must ask · Interrupts you');
  });

  it('says nothing of must ask without a reason', () => {
    const { el } = render(question(ticketQ()));
    expect(el.textContent).not.toContain('Must ask');
  });

  function render(c: NeedCard, over: Record<string, unknown> = {}) {
    const f = TestBed.createComponent(NeedCardComponent);
    f.componentRef.setInput('card', c);
    f.componentRef.setInput('now', NOW);
    for (const [k, v] of Object.entries(over)) f.componentRef.setInput(k, v);
    const out: unknown[] = [];
    f.componentInstance.reply.subscribe((r: Reply) => out.push(r));
    f.componentInstance.approve.subscribe(() => out.push('approve'));
    f.componentInstance.openTicket.subscribe(() => out.push('ticket'));
    f.componentInstance.open.subscribe(() => out.push('open'));
    f.componentInstance.jump.subscribe(() => out.push('jump'));
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const buttons = () => [...el.querySelectorAll<HTMLButtonElement>('.btns button')];
    const press = (label: string) => buttons().find((b) => b.textContent!.trim() === label)!.click();
    return { f, el, out, buttons, press, labels: () => buttons().map((b) => b.textContent!.trim()) };
  }

  it('a permission is answered on it; Allow is the primary one', () => {
    const { el, out, labels, press, buttons } = render(question(permission()));
    expect(el.textContent).toContain('Bash ls');
    expect(el.querySelector('.time')!.textContent!.trim()).toBe('4m');
    expect(labels()).toEqual(['Allow', 'Reject']);
    expect(buttons().map((b) => b.classList.contains('primary'))).toEqual([true, false]);
    press('Reject');
    expect(out).toEqual([{ type: 'option', optionId: 'no' }]);
  });

  it('the second press of a double click sends nothing', () => {
    const { out, buttons } = render(question(permission()));
    buttons()[0].dispatchEvent(new MouseEvent('click', { bubbles: true, detail: 2 }));
    expect(out).toEqual([]);
  });

  it('a subagent’s question starts with its name, and says how many more wait', () => {
    const { el } = render(question(permission({ agentId: 'sub' }), 1));
    expect(el.querySelector('.q')!.textContent).toBe('tests: Bash ls');
    expect(el.textContent).toContain('+1 more');
  });

  it('what is too long for a card is answered beside it', () => {
    const one = render(question(choice(1)));
    expect(one.labels()).toEqual(['First', 'Other…']);
    one.press('Other…');
    expect(one.out).toEqual(['open']);
    expect(render(question(choice(2))).labels()).toEqual(['Answer…']);
  });

  it('a ticket’s question offers what fits it', () => {
    const { el, out, labels, press } = render(question(ticketQ(), 0, { title: 'Find bar' }));
    expect(el.textContent).toContain('Find bar');
    expect(el.textContent).toContain('T-87 · hmux');
    expect(labels()).toEqual(['Approve', 'Request changes…']);
    press('Approve');
    press('Request changes…');
    expect(out).toEqual([{ type: 'approve' }, 'ticket']);
    expect(render(question(ticketQ({ planChange: true }))).labels()).toEqual(['Review…']);
    expect(render(question(ticketQ({ approval: false }))).labels()).toEqual(['Answer…']);
  });

  it('its head opens the agent, or the ticket when there is none', () => {
    const { out, el } = render(question(permission()));
    el.querySelector<HTMLElement>('.pick')!.click();
    expect(out).toEqual(['open']);
    const gone = render(question(ticketQ(), 0, { agent: null }));
    gone.el.querySelector<HTMLElement>('.pick')!.click();
    expect(gone.out).toEqual(['ticket']);
  });

  it('a ticket that waits for the merge shows its size', () => {
    const { el, out, labels, press } = render(merge());
    expect(el.textContent).toContain('T-95 · hmux');
    expect(el.querySelector('.q')!.textContent!.trim()).toBe('Reviewer passed. Merge into master?');
    expect(el.querySelector('.diff')!.textContent!.replace(/\s+/g, ' ').trim()).toBe('7 files +214 −38');
    expect(labels()).toEqual(['Approve', 'Request changes…']);
    press('Approve');
    press('Request changes…');
    expect(out).toEqual(['approve', 'ticket']);
  });

  it('one file is one file, and without a passed review it does not claim one', () => {
    const { el } = render(merge({ diffStat: [1, 2, 0], reviewVerdict: 'gave_up', baseBranch: null }));
    expect(el.querySelector('.diff')!.textContent!.replace(/\s+/g, ' ').trim()).toBe('1 file +2 −0');
    expect(el.querySelector('.q')!.textContent!.trim()).toBe('Merge?');
  });

  it('says why the last merge failed', () => {
    expect(render(merge({ lastError: 'checkout is dirty' })).el.textContent).toContain('checkout is dirty');
  });

  it('a terminal’s own prompt is answered in its tab', () => {
    const { el, out, labels, press } = render(card({ kind: 'open', line: 'Needs permission: Bash' }));
    expect(el.textContent).toContain('Needs permission: Bash');
    expect(labels()).toEqual(['Open']);
    press('Open');
    expect(out).toEqual(['jump']);
  });

  it('busy, nothing can be sent; a note is read out', () => {
    const { el, buttons } = render(question(permission()), { busy: true, note: 'the board is not ready' });
    expect(buttons().every((b) => b.disabled)).toBe(true);
    expect(el.querySelector('[role=status]')!.textContent).toBe('the board is not ready');
  });

  it('long labels wrap inside it', () => {
    const { f, buttons } = render(question(permission({ options: [{ id: 'yes', label: 'x'.repeat(200), kind: 'allow_once' }] })));
    document.body.appendChild(f.nativeElement);
    const css = getComputedStyle(buttons()[0]);
    expect([css.whiteSpace, css.overflowWrap, css.maxWidth]).toEqual(['normal', 'anywhere', '100%']);
    f.nativeElement.remove();
  });
});
