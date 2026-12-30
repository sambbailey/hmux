import { Component, signal, viewChild } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi } from './api.service';
import { ChatDrafts } from './chat-drafts';
import { MenuSection } from './command-menu.component';
import { BoxMessage, MessageBoxComponent, loadMessageEditor } from './message-box.component';
import { boxField, chips as inline } from './message-box.testing';
import { mentionLink } from './mentions';
import { ServerCalls } from './overview/server-calls.service';
import { VoiceService } from './voice.service';
import { fakeVoice } from './voice.testing';
import { WorkspaceStore } from './workspace-store';

@Component({
  imports: [MessageBoxComponent],
  template: `@if (shown()) {
    <hmx-message-box [ownerKey]="key()" [workspaceId]="'w'" [agentId]="agentId()" placeholder="Say it" [commands]="commands()" [stoppable]="stoppable()" [canSendEmpty]="canSendEmpty()" [leaveCmdEnter]="leave()" [agentNeedsWords]="needsWords()"
      (sent)="sent.push($event)" (stop)="stops = stops + 1" />
  }`,
})
class Host {
  shown = signal(true);
  key = signal('w:new:0');
  agentId = signal<string | null>(null);
  commands = signal<((q: string) => MenuSection[]) | null>(null);
  stoppable = signal(false);
  canSendEmpty = signal(false);
  leave = signal(false);
  needsWords = signal(false);
  sent: BoxMessage[] = [];
  stops = 0;
  box = viewChild.required(MessageBoxComponent);
}

const found = [{ path: '/r/board/', name: 'board/', dir: true, detail: '' }, { path: '/r/board.ts', name: 'board.ts', dir: false, detail: '' }];
const board = { id: 'ag1', name: 'Board', status: 'idle', kind: 'acp' } as AgentDto;

async function setup(over: Record<string, unknown> = {}, before?: (h: Host) => void) {
  await loadMessageEditor();
  const { voice, api: mic } = await fakeVoice();
  const agents = [board];
  let onDrop: (e: { type: string; paths: string[] }) => void = () => {};
  const api = {
    filesSearch: vi.fn(async (..._a: unknown[]) => found),
    imagePreview: vi.fn(async () => ''),
    onFileDrop: vi.fn(async (cb: typeof onDrop) => ((onDrop = cb), () => {})),
    ...over,
  };
  TestBed.configureTestingModule({
    providers: [
      { provide: HmuxApi, useValue: api },
      { provide: VoiceService, useValue: voice },
      { provide: ServerCalls, useValue: { lastActions: signal(new Map()), watchActions: () => () => {} } },
      { provide: WorkspaceStore, useValue: { workspaces: () => [{ id: 'w', agents }], workspaceOf: () => ({ id: 'w', agents }), agentById: (id: string | null) => agents.find((a) => a.id === id) ?? null } },
    ],
  });
  const f = TestBed.createComponent(Host);
  before?.(f.componentInstance);
  const el = f.nativeElement as HTMLElement;
  document.body.appendChild(el);
  const settle = async (ms = 0) => {
    if (ms) await new Promise((r) => setTimeout(r, ms));
    for (let i = 0; i < 4; i++) {
      f.detectChanges();
      await f.whenStable();
      await new Promise((r) => setTimeout(r));
    }
  };
  await settle();
  const field = () => boxField(el);
  const type = async (v: string) => {
    field().type(v);
    await settle(v.includes('@') ? 100 : 0);
  };
  const key = async (k: string, extra: KeyboardEventInit = {}) => {
    const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...extra });
    field().el.dispatchEvent(e);
    await settle();
    return e;
  };
  const chips = () => [...el.querySelectorAll('.f-name')].map((c) => c.textContent);
  return { f, h: f.componentInstance, el, api, settle, field, type, key, chips, inline: () => inline(el), mic, drop: (type: string, paths: string[] = []) => onDrop({ type, paths }) };
}

describe('MessageBoxComponent', () => {
  afterEach(() => document.body.replaceChildren());

  it('keeps text and chips by its key', async () => {
    const t = await setup();
    await t.type('later');
    t.drop('drop', ['/r/a.ts']);
    t.h.shown.set(false);
    await t.settle();
    t.h.shown.set(true);
    await t.settle();
    expect(t.field().value).toBe('later');
    expect(t.chips()).toEqual(['a.ts']);
  });

  it('changing the key swaps the draft', async () => {
    const t = await setup();
    await t.type('for the first');
    t.h.key.set('w:9');
    await t.settle();
    expect(t.field().value).toBe('');
    await t.type('for the second');
    const drafts = TestBed.inject(ChatDrafts);
    expect([drafts.get('w:new:0'), drafts.get('w:9')]).toEqual(['for the first', 'for the second']);
  });

  it('shows what someone else put in its draft', async () => {
    const t = await setup();
    TestBed.inject(ChatDrafts).set('w:new:0', 'from ⌘K');
    await t.settle();
    expect(t.field().value).toBe('from ⌘K');
  });

  it('@ searches the workspace when there is no agent, and adds what is picked', async () => {
    const t = await setup();
    await t.type('see @bo');
    expect(t.api.filesSearch).toHaveBeenCalledWith({ workspaceId: 'w' }, 'bo');
    expect(t.el.querySelector('.slash.at')!.textContent).toContain('Board');
    await t.key('ArrowDown');
    await t.key('ArrowDown');
    await t.key('Enter');
    expect(t.inline()).toEqual(['board.ts']);
    expect(t.chips()).toEqual([]);
    expect(t.field().value).toBe(`see ${mentionLink('/r/board.ts')} `);
    expect(t.h.sent).toEqual([]);
  });

  it('@ searches from the agent when there is one', async () => {
    const t = await setup({}, (h) => h.agentId.set('a1'));
    await t.type('@bo');
    expect(t.api.filesSearch).toHaveBeenCalledWith({ agentId: 'a1' }, 'bo');
  });

  it("lists agents even when files can't be searched", async () => {
    const t = await setup({ filesSearch: vi.fn().mockRejectedValue('unknown method') });
    await t.type('@bo');
    expect(t.el.querySelector('.slash.at')!.textContent).toContain('Board');
    await t.key('Enter');
    expect(t.inline()).toEqual(['Board']);
  });

  it('↵ sends, ⇧↵ does not, and expanded needs ⌘↵', async () => {
    const t = await setup();
    await t.type(' go ');
    await t.key('Enter', { shiftKey: true });
    expect(t.h.sent).toEqual([]);
    await t.key('Enter');
    expect(t.h.sent).toEqual([{ text: 'go', files: [], now: false }]);
    t.el.querySelector<HTMLElement>('.expand')!.click();
    await t.settle();
    await t.key('Enter');
    expect(t.h.sent.length).toBe(1);
    await t.key('Enter', { metaKey: true });
    expect(t.h.sent[1]).toEqual({ text: 'go', files: [], now: true });
  });

  it('sending leaves the box as it was until the parent clears it', async () => {
    const t = await setup();
    await t.type('go');
    await t.key('Enter');
    expect(t.field().value).toBe('go');
    t.h.box().clear();
    await t.settle();
    expect(t.field().value).toBe('');
    t.h.box().giveBack('go', ['/r/a.ts']);
    await t.settle();
    expect([t.field().value, t.chips()]).toEqual(['go', ['a.ts']]);
  });

  it('an empty box sends only when it may', async () => {
    const t = await setup();
    const send = () => t.el.querySelector<HTMLButtonElement>('.send')!;
    expect(send().disabled).toBe(true);
    t.h.canSendEmpty.set(true);
    await t.settle();
    send().click();
    expect(t.h.sent).toEqual([{ text: '', files: [], now: false }]);
  });

  it('leaves ⌘↵ to the page only while there is nothing to send', async () => {
    const t = await setup({}, (h) => h.leave.set(true));
    expect((await t.key('Enter', { metaKey: true })).defaultPrevented).toBe(false);
    await t.type('x');
    expect((await t.key('Enter', { metaKey: true })).defaultPrevented).toBe(true);
    expect(t.h.sent.length).toBe(1);
  });

  it('Esc stops only what can be stopped', async () => {
    const t = await setup();
    await t.key('Escape');
    expect(t.h.stops).toBe(0);
    t.h.stoppable.set(true);
    await t.settle();
    await t.key('Escape');
    expect(t.h.stops).toBe(1);
  });

  it('/ opens nothing without commands', async () => {
    const t = await setup();
    await t.type('/co');
    expect(t.el.querySelector('.slash')).toBeNull();
    t.h.commands.set(() => [{ heading: 'Commands', rows: [{ id: 'cmd:compact', label: '/compact', enabled: true }] }]);
    await t.settle();
    expect(t.el.querySelector('.slash')).not.toBeNull();
    await t.key('Enter');
    expect(t.field().value).toBe('/compact ');
  });

  const link = mentionLink('agent:ag1/Board');

  /** Types `before@bo|after` and picks the first row, the agent. */
  async function mention(t: Awaited<ReturnType<typeof setup>>, before: string, after = '') {
    t.field().type(`${before}@bo${after}`);
    t.field().select(before.length + 3);
    await t.settle(100);
    await t.key('Enter');
  }

  it('a picked chip lies in the sentence, and is sent there', async () => {
    const t = await setup();
    await mention(t, 'ask ', ' about it');
    expect(t.field().value).toBe(`ask ${link} about it`);
    expect(t.field().el.textContent).toBe('ask Board about it');
    await t.key('Enter');
    expect(t.h.sent).toEqual([{ text: `ask ${link} about it`, files: [], now: false }]);
  });

  it('a dropped file stays above the text', async () => {
    const t = await setup();
    t.drop('drop', ['/r/a.ts']);
    await t.settle();
    expect([t.chips(), t.inline(), t.field().value]).toEqual([['a.ts'], [], '']);
  });

  it('keeps chips and a mid-text caret when hidden, and when keys swap back', async () => {
    const t = await setup();
    await mention(t, 'a ', ' b');
    t.field().select(1);
    t.h.shown.set(false);
    await t.settle();
    t.h.shown.set(true);
    await t.settle();
    expect([t.inline(), t.field().caret]).toEqual([['Board'], 1]);
    t.h.key.set('w:9');
    await t.settle();
    expect(t.field().value).toBe('');
    t.h.key.set('w:new:0');
    await t.settle();
    expect([t.field().value, t.field().caret]).toEqual([`a ${link} b`, 1]);
  });

  it('dictation after a chip starts with a space', async () => {
    const t = await setup();
    const at = `see ${link}`;
    t.field().type(at);
    await t.settle();
    await t.key(' ', { code: 'Space', altKey: true });
    t.mic.emit({ t: 'text', settled: 'now', volatile: '' });
    await t.settle();
    expect(t.field().value).toBe(`${at} now`);
  });

  /** One dictation, each live update reaching the field on its own. */
  async function dictate(t: Awaited<ReturnType<typeof setup>>, updates: [settled: string, volatile: string][]) {
    await t.key(' ', { code: 'Space', altKey: true });
    for (const [settled, volatile] of updates) {
      t.mic.emit({ t: 'text', settled, volatile });
      await t.settle();
    }
  }

  async function endDictation(t: Awaited<ReturnType<typeof setup>>) {
    t.mic.emit({ t: 'ended' });
    await t.settle();
  }

  it('one undo takes back a whole dictation, redo brings it back', async () => {
    const t = await setup();
    t.field().type('fix');
    await t.settle();
    await dictate(t, [['', 'please'], ['', 'please fix'], ['please fix the test', '']]);
    await endDictation(t);
    expect(t.field().value).toBe('fix please fix the test');
    t.field().undo();
    expect(t.field().value).toBe('fix');
    t.field().redo();
    expect(t.field().value).toBe('fix please fix the test');
  });

  it('two dictations are two undo steps', async () => {
    const t = await setup();
    await dictate(t, [['', 'one']]);
    await endDictation(t);
    await dictate(t, [['', 'two'], ['', 'two three']]);
    await endDictation(t);
    t.field().undo();
    expect(t.field().value).toBe('one');
    t.field().undo();
    expect(t.field().value).toBe('');
  });

  it('undo after Esc brings the whole cancelled dictation back', async () => {
    const t = await setup();
    await dictate(t, [['', 'oops'], ['', 'oops again']]);
    await t.key('Escape');
    expect(t.field().value).toBe('');
    t.field().undo();
    expect(t.field().value).toBe('oops again');
    t.field().undo();
    expect(t.field().value).toBe('');
  });

  it('an agent alone is nothing to send where words are needed', async () => {
    const t = await setup();
    t.h.needsWords.set(true);
    await mention(t, '');
    expect(t.el.querySelector<HTMLButtonElement>('.send')!.disabled).toBe(true);
    await t.type(`${link} go`);
    expect(t.el.querySelector<HTMLButtonElement>('.send')!.disabled).toBe(false);
  });

  it('keeps words put in and focus asked for before the field was there', async () => {
    const t = await setup();
    t.h.shown.set(false);
    await t.settle();
    t.h.shown.set(true);
    t.f.detectChanges();
    t.h.box().insert('early');
    t.h.box().focus();
    await t.settle();
    expect(t.field().value).toBe('early');
    expect(document.activeElement).toBe(t.field().el);
  });
});
