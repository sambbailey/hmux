import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi, TermUse } from '../api.service';
import { Toasts } from '../toasts.service';
import { TermLinkLineComponent } from './term-link-line.component';
import { TermLinks } from './term-link-store';

const term = (guide = false): AgentDto => ({ id: 't1', name: 'Sporerack', status: 'idle', kind: 'shell', link: { agentId: 'c1', name: 'Fix login', guide, opened: false } });

async function render(o: { use?: Partial<TermUse>; guide?: boolean; narrow?: boolean; fails?: boolean } = {}) {
  const act = () => vi.fn(async () => { if (o.fails) throw new Error('gone'); });
  const api = { takeOverTerminal: act(), handBackTerminal: act(), setTerminalGuide: act(), terminalNotAPassword: act(), terminalUses: async () => (o.use ? [{ termId: 't1', by: null, agentId: 'c1', name: 'Fix login', secret: false, ...o.use }] : []) };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  await TestBed.inject(TermLinks).refresh();
  const f = TestBed.createComponent(TermLinkLineComponent);
  document.body.appendChild(f.nativeElement);
  f.componentRef.setInput('agent', term(o.guide));
  f.componentRef.setInput('narrow', !!o.narrow);
  const acted = vi.fn();
  f.componentInstance.acted.subscribe(acted);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const buttons = () => [...el.querySelectorAll('button')].map((b) => b.textContent!.trim());
  const click = async (label: string) => {
    [...el.querySelectorAll('button')].find((b) => b.textContent!.trim().startsWith(label))!.click();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  return { api, el, buttons, click, acted, said: () => el.querySelector('[role=status]')?.textContent!.trim() ?? null };
}

describe('TermLinkLineComponent', () => {
  afterEach(() => document.body.querySelectorAll('[ng-version]').forEach((e) => e.remove()));

  it('linked and idle: who can use it, and the mode', async () => {
    const t = await render();
    expect([t.said(), t.buttons()]).toEqual(['Fix login can use it', ['Drive']]);
    expect(t.el.querySelector('hmx-claude-mark')).toBeTruthy();
  });

  it('while the agent uses it, Take over', async () => {
    const t = await render({ use: { by: 'agent' } });
    expect([t.said(), t.buttons()]).toEqual(['Fix login is using it', ['Drive', 'Take over']]);
    await t.click('Take over');
    expect(t.api.takeOverTerminal).toHaveBeenCalledWith('t1');
    expect(t.acted).toHaveBeenCalled();
  });

  it('after a take-over only Hand back', async () => {
    const t = await render({ use: { by: 'owner' } });
    expect([t.said(), t.buttons()]).toEqual([null, ['Hand back']]);
    await t.click('Hand back');
    expect(t.api.handBackTerminal).toHaveBeenCalledWith('t1');
  });

  it('the mode menu switches between Drive and Guide', async () => {
    const t = await render();
    await t.click('Drive');
    expect([...t.el.querySelectorAll('[role=menuitem]')].map((r) => r.textContent!.trim())).toEqual(['DriveFix login types', 'GuideYou type']);
    await t.click('Guide');
    expect(t.api.setTerminalGuide).toHaveBeenCalledWith('t1', true);
    expect(t.el.querySelector('[role=menu]')).toBeNull();
    expect((await (TestBed.resetTestingModule(), render({ guide: true }))).said()).toBe('Fix login is watching');
  });

  it('picking the mode it is in asks for nothing: it would end the agent’s hold', async () => {
    const t = await render({ use: { by: 'agent' } });
    await t.click('Drive');
    (t.el.querySelector('[role=menuitem]') as HTMLElement).click();
    expect(t.api.setTerminalGuide).not.toHaveBeenCalled();
  });

  it('a password: says to type it here, and Not a password', async () => {
    const t = await render({ use: { by: 'agent', secret: true } });
    expect([t.said(), t.buttons()]).toEqual(['Type your password here', ['Not a password', 'Take over']]);
    await t.click('Not a password');
    expect(t.api.terminalNotAPassword).toHaveBeenCalledWith('t1');
  });

  it('a password nobody holds the terminal for has nothing to take over', async () => {
    expect((await render({ use: { secret: true } })).buttons()).toEqual(['Not a password']);
  });

  it('in a narrow pane the button stays and the mode goes', async () => {
    expect((await render({ narrow: true, use: { by: 'agent' } })).buttons()).toEqual(['Take over']);
    TestBed.resetTestingModule();
    expect((await render({ narrow: true, use: { by: 'owner' } })).buttons()).toEqual(['Hand back']);
    TestBed.resetTestingModule();
    expect((await render({ narrow: true, use: { by: 'agent', secret: true } })).buttons()).toEqual(['Not a password']);
  });

  it('says when it did not work', async () => {
    const t = await render({ fails: true, use: { by: 'agent' } });
    await t.click('Take over');
    expect(TestBed.inject(Toasts).notice()).toContain('gone');
  });
});
