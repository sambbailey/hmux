import { loadMessageEditor } from './message-box.component';
import { boxField, chips as inline } from './message-box.testing';
import { loadFileIcons } from './file-icon.component';
import { ComponentFixture, TestBed } from '@angular/core/testing';
import { By } from '@angular/platform-browser';
import { ChatFooterComponent } from './chat-footer.component';
import { PickerShortcuts } from './picker-shortcuts.service';
import { BoardService } from './board/board.service';
import { Component, signal, viewChild } from '@angular/core';
import { AcpBlocksEvent, AcpCommand, AcpCommandsEvent, AcpConfigEvent, AcpConfigOption, AcpQueued, AcpQueueEvent, AcpStateEvent, AcpSubagentDto, AcpTabState, AgentDto, AboutYouDto, BoardConfirmDto, RuleSuggestionDto, WorkspaceDto, BoardConfirmsEvent, ChatBlock, HmuxApi } from './api.service';
import { OverviewViewService } from './overview/overview-view.service';
import { ChatDrafts, ChatPaneComponent } from './chat-pane.component';
import { BRIEF_PROMPT } from './handoff';
import { ServerCalls } from './overview/server-calls.service';
import { LinkedService } from './linked.service';
import { WorkspaceStore } from './workspace-store';
import { VoiceService } from './voice.service';
import { fakeVoice } from './voice.testing';
import { DONE_MS, SubagentNames } from './subagent-names.service';
import { ClaudeHere } from './claude-here.service';

beforeAll(() => loadMessageEditor());

const agent = (status = 'idle'): AgentDto => ({ id: 'a1', name: 'Claude', status, kind: 'acp', statusChangedMs: Date.now() });

@Component({
  imports: [ChatPaneComponent],
  template: `<hmx-chat-pane [agent]="agent()" [leadName]="leadName()" [hasTeammates]="hasTeammates()" [active]="active()" [readOnly]="readOnly()" [embedded]="embedded()" [peek]="peek()" [boxOnly]="boxOnly()" [mock]="mock()" (openMock)="opened = opened + 1" (scrolledUp)="up = $event" (sent)="sends = sends + 1" (draftChange)="holds = $event" (login)="logins = logins + 1" />`,
})
class Host {
  agent = signal(agent());
  leadName = signal<string | null>(null);
  hasTeammates = signal(false);
  active = signal(true);
  readOnly = signal(false);
  embedded = signal(false);
  peek = signal(false);
  boxOnly = signal(false);
  mock = signal(false);
  opened = 0;
  up = false;
  sends = 0;
  holds = false;
  logins = 0;
  pane = viewChild.required(ChatPaneComponent);
}

const text = (t: string): ChatBlock => ({ kind: 'text', text: t });
const prompt = (t: string): ChatBlock => ({ kind: 'prompt', text: t });

function setup(state: AcpTabState = { type: 'not_started' }, blocks: ChatBlock[] = [], over: Record<string, unknown> = {}, voice?: VoiceService) {
  let onBlocks: (e: AcpBlocksEvent) => void = () => {};
  let onState: (e: AcpStateEvent) => void = () => {};
  let onCommands: (e: AcpCommandsEvent) => void = () => {};
  let onConfig: (e: AcpConfigEvent) => void = () => {};
  let onDrop: (e: { type: string; paths: string[] }) => void = () => {};
  let onQueue: (e: AcpQueueEvent) => void = () => {};
  let onNotice: (e: { agentId: string; message: string }) => void = () => {};
  let onConfirms: (e: BoardConfirmsEvent) => void = () => {};
  let onAboutYou: (e: AboutYouDto) => void = () => {};
  const api = {
    aboutYou: vi.fn().mockResolvedValue({ available: true, writable: true, enabled: true, max: 30, rules: [], suggestions: [] } as AboutYouDto),
    localModels: vi.fn().mockResolvedValue([]),
    onAboutYouChanged: vi.fn((cb: (e: AboutYouDto) => void) => ((onAboutYou = cb), Promise.resolve(() => {}))),
    aboutYouAnswer: vi.fn().mockResolvedValue(undefined),
    boardConfirms: vi.fn().mockResolvedValue([] as BoardConfirmDto[]),
    onBoardConfirms: vi.fn((cb: (e: BoardConfirmsEvent) => void) => ((onConfirms = cb), Promise.resolve(() => {}))),
    boardConfirmRespond: vi.fn().mockResolvedValue(undefined),
    acpTeamTasks: vi.fn().mockResolvedValue([]),
    onAcpSubagents: vi.fn(() => Promise.resolve(() => {})),
    acpQueue: vi.fn().mockResolvedValue([] as AcpQueued[]),
    acpUnqueue: vi.fn().mockResolvedValue(null),
    acpBeginEdit: vi.fn().mockResolvedValue(true),
    acpEndEdit: vi.fn().mockResolvedValue(true),
    acpSendNow: vi.fn().mockResolvedValue(undefined),
    onAcpQueue: vi.fn((cb: (e: AcpQueueEvent) => void) => ((onQueue = cb), Promise.resolve(() => {}))),
    onAcpNotice: vi.fn((cb: (e: { agentId: string; message: string }) => void) => ((onNotice = cb), Promise.resolve(() => {}))),
    acpState: vi.fn().mockResolvedValue(state),
    acpBlocks: vi.fn().mockResolvedValue({ blocks, next: blocks.length }),
    acpPrompt: vi.fn().mockResolvedValue(undefined),
    imagePreview: vi.fn((path: string) => Promise.resolve(`data:image/png;base64,${path.length}`)),
    savePastedImage: vi.fn((_data: string, mime: string) => Promise.resolve(`/data/pasted/pasted-1.${mime.split('/')[1]}`)),
    acpCancel: vi.fn().mockResolvedValue(undefined),
    acpPermission: vi.fn().mockResolvedValue(undefined),
    acpAnswerQuestion: vi.fn().mockResolvedValue(undefined),
    acpResume: vi.fn().mockResolvedValue(false),
    restartAgent: vi.fn().mockResolvedValue(undefined),
    onAcpBlocks: vi.fn((cb: (e: AcpBlocksEvent) => void) => ((onBlocks = cb), Promise.resolve(() => {}))),
    onAcpState: vi.fn((cb: (e: AcpStateEvent) => void) => ((onState = cb), Promise.resolve(() => {}))),
    acpCommands: vi.fn().mockResolvedValue([{ name: 'compact', description: 'Compact the conversation', hint: null }] as AcpCommand[]),
    acpConfig: vi.fn().mockResolvedValue([] as AcpConfigOption[]),
    acpSetConfig: vi.fn().mockResolvedValue(undefined),
    onAcpConfigError: vi.fn(() => Promise.resolve(() => {})),
    onAcpConfig: vi.fn((cb: (e: AcpConfigEvent) => void) => ((onConfig = cb), Promise.resolve(() => {}))),
    getSettings: vi.fn().mockResolvedValue({ claudeArgs: '', banners: true, sound: true, fontSize: 13 }),
    onSettingsChanged: vi.fn(() => Promise.resolve(() => {})),
    acpReload: vi.fn().mockResolvedValue(undefined),
    acpLastReply: vi.fn().mockResolvedValue(null as string | null),
    acpRollover: vi.fn().mockResolvedValue(undefined),
    acpHoldAutoCompact: vi.fn().mockResolvedValue(undefined),
    setFocusedAgent: vi.fn().mockResolvedValue(undefined),
    authStatus: vi.fn().mockResolvedValue({ loggedIn: true, email: 'a@b.c', orgName: null, plan: null }),
    authLogin: vi.fn().mockResolvedValue({ type: 'done' }),
    authLogout: vi.fn().mockResolvedValue(undefined),
    onAcpCommands: vi.fn((cb: (e: AcpCommandsEvent) => void) => ((onCommands = cb), Promise.resolve(() => {}))),
    ...over,
    onFileDrop: vi.fn((cb: (e: { type: string; paths: string[] }) => void) => ((onDrop = cb), Promise.resolve(() => {}))),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }, { provide: ServerCalls, useValue: { lastActions: signal(new Map([['fix', 'Edit session.rs']])), watchActions: () => () => {} } }, ...(voice ? [{ provide: VoiceService, useValue: voice }] : [])] });
  const f = TestBed.createComponent(Host);
  const el = f.nativeElement as HTMLElement;
  return {
    f,
    el,
    api,
    pushState: (s: AcpTabState) => onState({ agentId: 'a1', state: s }),
    pushBlocks: (from: number) => onBlocks({ agentId: 'a1', from }),
    pushCommands: (agentId: string, commands: AcpCommand[]) => onCommands({ agentId, commands }),
    pushConfig: (agentId: string, options: AcpConfigOption[]) => onConfig({ agentId, options }),
    drop: (type: string, paths: string[] = []) => onDrop({ type, paths }),
    pushQueue: (queue: AcpQueued[]) => onQueue({ agentId: 'a1', queue }),
    pushNotice: (agentId: string, message: string) => onNotice({ agentId, message }),
    pushConfirms: (confirms: BoardConfirmDto[]) => onConfirms({ confirms }),
    pushRules: (suggestions: RuleSuggestionDto[]) =>
      onAboutYou({ available: true, writable: true, enabled: true, max: 30, rules: [], suggestions }),
  };
}

async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  for (let i = 0; i < 6; i++) {
    await Promise.resolve();
    f.detectChanges();
    await f.whenStable();
  }
}
const q = (el: HTMLElement, sel: string) => el.querySelector<HTMLElement>(sel);
const qa = (el: HTMLElement, sel: string) => Array.from(el.querySelectorAll<HTMLElement>(sel));
const input = (el: HTMLElement) => boxField(el);
function type(el: HTMLElement, value: string) {
  input(el).type(value);
}
const key = (el: HTMLElement, k: string, extra: KeyboardEventInit = {}) =>
  input(el).el.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...extra }));

describe('ChatPaneComponent read-only', () => {
  it('hides the composer and its footer, keeping the transcript', async () => {
    const { f, el } = setup({ type: 'ready' });
    f.componentInstance.readOnly.set(true);
    f.detectChanges();
    await flush(f);
    expect(q(el, '.composer')).toBeNull();
    expect(q(el, 'hmx-chat-footer')).toBeNull();
    f.componentInstance.readOnly.set(false);
    await flush(f);
    expect(q(el, '.composer')).toBeTruthy();
  });
});

describe('ChatPaneComponent embedded (a ticket planning chat)', () => {
  it('hides hmux\'s opening brief, and has the footer without a mode', async () => {
    const { f, el } = setup({ type: 'ready' }, [
      { kind: 'prompt', text: 'You are planning ticket T-9' },
      { kind: 'text', text: 'Two questions first.' },
      { kind: 'prompt', text: 'Same as tabs' },
    ] as ChatBlock[]);
    f.componentInstance.embedded.set(true);
    f.detectChanges();
    await flush(f);
    expect(el.textContent).not.toContain('You are planning ticket');
    expect(el.textContent).toContain('Two questions first.');
    expect(el.textContent).toContain('Same as tabs');
    expect(qa(el, 'hmx-chat-footer hmx-option-picker').length).toBe(2);
    expect(q(el, 'hmx-voice-pill')).not.toBeNull();
    expect(q(el, '.foot .f-hint')!.textContent).toBe('⏎ send · ⇧⏎ new line');
    expect(q(el, '.composer')).toBeTruthy();
  });

  it('⇧Tab and ⌥M change no mode', async () => {
    const startPick = vi.fn().mockResolvedValue(undefined);
    const { el } = await planning({ type: 'ready' }, [], { acpSetStartPick: startPick });
    input(el).el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true }));
    input(el).el.dispatchEvent(new KeyboardEvent('keydown', { key: 'µ', code: 'KeyM', altKey: true, bubbles: true, cancelable: true }));
    expect(startPick).not.toHaveBeenCalled();
    expect(q(el, '[role=listbox]')).toBeNull();
  });

  it('says it waits for the answer', async () => {
    const { f, el } = await planning(speed);
    expect(q(el, '.foot .f-status')!.textContent).toBe('Waiting for your answer');
    type(el, 'yes');
    f.detectChanges();
    expect(q(el, '.foot .f-hint')!.textContent).toBe('⏎ queue · esc to stop');
  });

  const speed: AcpTabState = {
    type: 'question',
    request_id: '41',
    message: 'm',
    fields: [
      { key: 'q0', title: 'Which first?', kind: 'single', options: [{ value: 'S', title: 'Speed' }, { value: 'L', title: 'Looks' }] },
      { key: 'q0_custom', title: 'Other', kind: 'text' },
    ],
  };
  async function planning(state: AcpTabState, blocks: ChatBlock[] = [], over: Record<string, unknown> = {}) {
    const t = setup(state, blocks, over);
    t.f.componentInstance.embedded.set(true);
    t.f.detectChanges();
    await flush(t.f);
    return t;
  }

  it('a planning chat\'s question offers Open mock only while there is one', async () => {
    const { f, el } = await planning(speed);
    const open = () => qa(el, 'hmx-question-card button').find((b) => b.textContent!.trim() === 'Open mock') ?? null;
    expect(open()).toBeNull();
    f.componentInstance.mock.set(true);
    f.detectChanges();
    expect(open()).not.toBeNull();
    (open() as HTMLButtonElement).click();
    expect(f.componentInstance.opened).toBe(1);
  });

  it('a question is the same card as in any Claude tab, over the box', async () => {
    const { f, el, api } = await planning(speed);
    expect(qa(el, 'hmx-question-card').length).toBe(1);
    const card = q(el, '.composer hmx-question-card')!;
    expect(card.textContent).toContain('Claude has a question');
    expect(card.querySelector('.q-msg')!.textContent).toBe('m');
    const [, looks] = card.querySelectorAll<HTMLInputElement>('input[type=radio]');
    looks.click();
    f.detectChanges();
    (qa(el, 'button').find((b) => b.textContent!.trim() === 'Submit') as HTMLButtonElement).click();
    expect(api.acpAnswerQuestion).toHaveBeenCalledExactlyOnceWith('a1', '41', 'accept', { q0: 'L' });
  });

  it('what is typed meanwhile waits its turn, as in any Claude tab', async () => {
    const { el, api } = await planning(speed);
    expect(input(el).placeholder).toBe('Message Claude…');
    type(el, 'yes, speed');
    key(el, 'Enter');
    expect(api.acpAnswerQuestion).not.toHaveBeenCalled();
    expect(api.acpPrompt).toHaveBeenCalled();
  });
});

describe('ChatPaneComponent in a ticket', () => {
  afterEach(() => document.body.replaceChildren());

  async function ticket(state: AcpTabState = { type: 'ready' }, blocks: ChatBlock[] = [], over: Record<string, unknown> = {}) {
    const t = setup(state, blocks, over);
    t.f.componentInstance.embedded.set(true);
    document.body.appendChild(t.el);
    t.f.detectChanges();
    await flush(t.f);
    const button = (name: string) => qa(t.el, 'button').find((b) => b.textContent!.trim() === name) as HTMLButtonElement | undefined;
    const chat = () => q(t.el, '.view')!.style.display !== 'none';
    return { ...t, host: t.f.componentInstance, button, chat };
  }
  const brief = prompt('You are planning ticket T-9');

  it('boxOnly hides the conversation and keeps the box, its text and its caret', async () => {
    const { f, el, host, chat } = await ticket({ type: 'ready' }, [brief, text('A plan')]);
    expect(chat()).toBe(true);
    type(el, 'and keep it small');
    const box = input(el);
    box.select(3);
    host.boxOnly.set(true);
    await flush(f);
    expect(chat()).toBe(false);
    expect(input(el).el).toBe(box.el);
    expect([box.value, box.caret]).toEqual(['and keep it small', 3]);
    expect(q(el, 'hmx-chat-footer')).not.toBeNull();
    host.boxOnly.set(false);
    await flush(f);
    expect(chat()).toBe(true);
  });

  it('says when the owner has scrolled up, and keeps the place while hidden', async () => {
    const { f, el, host } = await ticket({ type: 'ready' }, [brief, text('A plan')]);
    const body = q(el, '.body')!;
    let height = 1000;
    Object.defineProperty(body, 'scrollHeight', { get: () => height, configurable: true });
    Object.defineProperty(body, 'clientHeight', { get: () => (height ? 300 : 0), configurable: true });
    body.scrollTop = 100;
    body.dispatchEvent(new Event('scroll'));
    expect(host.up).toBe(true);
    host.boxOnly.set(true);
    height = 0;
    await flush(f);
    body.scrollTop = 0;
    body.dispatchEvent(new Event('scroll'));
    expect(host.up).toBe(true);
    height = 1000;
    host.boxOnly.set(false);
    await flush(f);
    expect(body.scrollTop).toBe(100);
    body.scrollTop = 700;
    body.dispatchEvent(new Event('scroll'));
    expect(host.up).toBe(false);
  });

  it('stays at the end when the pane gets shorter, unless the owner scrolled up', async () => {
    let resized: () => void = () => {};
    vi.stubGlobal('ResizeObserver', class {
      constructor(private readonly cb: () => void) {}
      // The message field watches its own size too.
      observe(el: Element) { if (el.classList.contains('body')) resized = this.cb; }
      disconnect() {}
    });
    const { f, el } = await ticket({ type: 'ready' }, [brief, text('A plan')]);
    const body = q(el, '.body')!;
    Object.defineProperty(body, 'scrollHeight', { get: () => 1000, configurable: true });
    Object.defineProperty(body, 'clientHeight', { get: () => 300, configurable: true });
    body.scrollTop = 700;
    body.dispatchEvent(new Event('scroll'));
    body.scrollTop = 400;
    resized();
    expect(body.scrollTop).toBe(1000);
    body.scrollTop = 100;
    body.dispatchEvent(new Event('scroll'));
    resized();
    expect(body.scrollTop).toBe(100);
    f.destroy();
    vi.unstubAllGlobals();
  });

  it('the ↵ that confirms an input method\'s word does not send', async () => {
    const { f, el, api } = await ticket({ type: 'ready' }, [brief]);
    type(el, 'はい');
    await flush(f);
    input(el).el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', keyCode: 229, bubbles: true, cancelable: true } as KeyboardEventInit));
    await flush(f);
    expect(api.acpPrompt).not.toHaveBeenCalled();
  });

  it('board cards still show with the chat hidden', async () => {
    const { f, el, host, pushConfirms } = await ticket({ type: 'ready' }, [brief]);
    host.boxOnly.set(true);
    pushConfirms([{ id: 5, agentId: 'a1', title: 'Create a ticket', detail: '' } as unknown as BoardConfirmDto]);
    await flush(f);
    expect(q(el, 'hmx-board-confirm-card')!.closest('.view')).toBeNull();
  });

  const choice: AcpTabState = {
    type: 'question',
    request_id: '41',
    message: 'm',
    fields: [
      { key: 'q0', title: 'How long?', kind: 'single', options: [{ value: '15', title: '15 minutes' }, { value: 'ask', title: 'Until it asks again' }] },
      { key: 'q0_custom', title: 'Other', kind: 'text' },
    ],
  };

  it('answering a question counts as a message', async () => {
    const { f, el, api, host } = await ticket(choice, [brief]);
    await flush(f);
    qa(el, 'hmx-question-card input[type=radio]')[1].click();
    f.detectChanges();
    (qa(el, 'button').find((b) => b.textContent!.trim() === 'Submit') as HTMLButtonElement).click();
    expect(api.acpAnswerQuestion).toHaveBeenCalledExactlyOnceWith('a1', '41', 'accept', { q0: 'ask' });
    expect(host.sends).toBe(1);
  });

  it('takes focus only when nothing else has it', async () => {
    const field = document.createElement('textarea');
    document.body.appendChild(field);
    field.focus();
    const t = setup({ type: 'ready' });
    t.f.componentInstance.embedded.set(true);
    document.body.appendChild(t.el);
    t.f.detectChanges();
    await new Promise((r) => setTimeout(r));
    expect(document.activeElement).toBe(field);
  });

  it('takes focus when the page has none', async () => {
    const { el } = await ticket();
    await new Promise((r) => setTimeout(r));
    expect(document.activeElement).toBe(input(el).el);
  });

  it('⌘↵ with an empty box is for the page; with text it is not', async () => {
    const { f, el, host } = await ticket();
    const page = vi.fn();
    document.body.addEventListener('keydown', page);
    const press = () => {
      const e = new KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true, cancelable: true });
      input(el).el.dispatchEvent(e);
      return e.defaultPrevented;
    };
    expect(press()).toBe(false);
    type(el, 'x');
    await flush(f);
    expect(host.holds).toBe(true);
    expect(press()).toBe(true);
    expect(host.sends).toBe(1);
    document.body.removeEventListener('keydown', page);
  });

  it('⇧Tab goes back to the ticket', async () => {
    const { el } = await ticket();
    const e = new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true });
    input(el).el.dispatchEvent(e);
    expect(e.defaultPrevented).toBe(false);
  });
});

describe('ChatPaneComponent width', () => {
  it('never grows past its pane: a long diff line scrolls inside the diff, not the window', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    // The pane is a flex item in a row (.sub-body): without min-width 0 its
    // minimum is its widest content (an unwrapped diff line), so it overflows the window.
    expect(getComputedStyle(q(t.el, 'hmx-chat-pane')!).minWidth).toBe('0px');
  });
});

describe('ChatPaneComponent team tasks', () => {
  const tasksBtn = (el: HTMLElement) => Array.from(el.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim() === 'Tasks');

  it('the Tasks button shows only when the lead has a teammate, and opens the list', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    expect(tasksBtn(t.el)).toBeUndefined();
    t.f.componentInstance.hasTeammates.set(true);
    await flush(t.f);
    tasksBtn(t.el)!.click();
    await flush(t.f);
    expect(q(t.el, 'hmx-team-tasks')).not.toBeNull();
    expect(t.api.acpTeamTasks).toHaveBeenCalledWith('a1');
  });
});

describe('ChatPaneComponent as a subagent tab', () => {
  const sub = (): AgentDto => ({ id: 's1', name: 'tests', status: 'idle', kind: 'acp', parentId: 'a1', statusChangedMs: Date.now() });

  it('says whose subagent it is', async () => {
    const t = setup({ type: 'ready' });
    t.f.componentInstance.agent.set(sub());
    t.f.componentInstance.leadName.set('Claude');
    await flush(t.f);
    expect(q(t.el, '.sub-head')!.textContent).toContain('From Claude · tests');
  });

  it('a plain Claude tab has no such header', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    expect(q(t.el, '.sub-head')).toBeNull();
  });

  it('Esc stops only the subagent', async () => {
    const t = setup({ type: 'running' });
    t.f.componentInstance.agent.set(sub());
    await flush(t.f);
    key(t.el, 'Escape');
    expect(t.api.acpCancel).toHaveBeenCalledWith('s1');
    expect(t.api.acpCancel).not.toHaveBeenCalledWith('a1');
  });

  it('typing in it prompts the subagent itself', async () => {
    const t = setup({ type: 'ready' });
    t.f.componentInstance.agent.set(sub());
    await flush(t.f);
    type(t.el, 'skip the integration suite');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('s1', 'skip the integration suite', []);
    expect(t.api.acpPrompt).not.toHaveBeenCalledWith('a1', expect.anything(), expect.anything());
  });
});

describe('ChatPaneComponent', () => {
  it('reports itself as the focused agent, so a relaunch reopens this tab', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    expect(t.api.setFocusedAgent).toHaveBeenCalledWith('a1');
  });

  it('a ticket’s embedded chat leaves the pane focus alone: the app reports it', async () => {
    const t = setup({ type: 'ready' });
    t.f.componentInstance.embedded.set(true);
    await flush(t.f);
    t.f.destroy();
    expect(t.api.setFocusedAgent).not.toHaveBeenCalled();
  });

  it('an inactive chat pane does not report itself as focused until it becomes active', async () => {
    const t = setup({ type: 'ready' });
    const claims = () => t.api.setFocusedAgent.mock.calls.filter((c: unknown[]) => c[0] !== null).length;
    t.f.componentInstance.active.set(false);
    await flush(t.f);
    expect(claims()).toBe(0);
    t.f.componentInstance.active.set(true);
    await flush(t.f);
    expect(claims()).toBe(1);
    expect(t.api.setFocusedAgent).toHaveBeenCalledWith('a1');
    // active -> inactive -> active reports again
    t.f.componentInstance.active.set(false);
    await flush(t.f);
    t.f.componentInstance.active.set(true);
    await flush(t.f);
    expect(claims()).toBe(2);
  });

  describe('keyboard in a split', () => {
    /** The caret in another pane of the split. */
    const other = () => {
      const cell = document.body.appendChild(document.createElement('hmx-agent-cell'));
      const field = cell.appendChild(document.createElement('textarea'));
      field.focus();
      return { cell, field };
    };
    const loaded = async (f: ComponentFixture<unknown>) => {
      await flush(f);
      await new Promise((r) => setTimeout(r, 5));
      await flush(f);
    };

    it('an inactive chat leaves the keyboard alone when it opens', async () => {
      const { cell, field } = other();
      const t = setup({ type: 'ready' });
      t.f.componentInstance.active.set(false);
      await loaded(t.f);
      expect(input(t.el)).toBeTruthy();
      expect(document.activeElement).toBe(field);
      cell.remove();
    });

    it('a chat that becomes the active pane takes the keyboard from the other one', async () => {
      const t = setup({ type: 'ready' });
      t.f.componentInstance.active.set(false);
      await loaded(t.f);
      const { cell } = other();
      t.f.componentInstance.active.set(true);
      await loaded(t.f);
      expect(document.activeElement).toBe(input(t.el).el);
      cell.remove();
    });

    it('but not from the page: text in it may be being selected', async () => {
      const t = setup({ type: 'ready' });
      t.f.componentInstance.active.set(false);
      await loaded(t.f);
      (document.activeElement as HTMLElement | null)?.blur();
      t.f.componentInstance.active.set(true);
      await loaded(t.f);
      expect(document.activeElement).toBe(document.body);
    });
  });

  // A focus left behind makes a finished tab you are not looking at go
  // straight to Idle, with no Done check and no banner.
  it('gives up focus when it goes inactive or is destroyed', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    expect(t.api.setFocusedAgent).toHaveBeenLastCalledWith('a1');
    t.f.componentInstance.active.set(false);
    await flush(t.f);
    expect(t.api.setFocusedAgent).toHaveBeenLastCalledWith(null);
    t.f.componentInstance.active.set(true);
    await flush(t.f);
    expect(t.api.setFocusedAgent).toHaveBeenLastCalledWith('a1');
    t.f.destroy();
    expect(t.api.setFocusedAgent).toHaveBeenLastCalledWith(null);
  });

  it('shows the context pill under the message box once usage is reported', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    expect(q(t.el, 'hmx-chat-footer .ctx')).toBeNull();
    t.f.componentInstance.agent.set({ ...agent(), contextPct: 28 });
    await flush(t.f);
    expect(q(t.el, 'hmx-chat-footer .ctx .pct')!.textContent).toBe('28%');
  });

  it('enter_sends_prompt_and_clears_input', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    type(t.el, '  fix the tests  ');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', 'fix the tests', []);
    expect(input(t.el).value).toBe('');
  });

  it('two_prompts_waiting_to_go_out_both_show_until_each_arrives', async () => {
    const t = setup({ type: 'ready' }, [], { acpPrompt: vi.fn(() => new Promise<void>(() => {})) });
    await flush(t.f);
    for (const text of ['first', 'second']) {
      type(t.el, text);
      key(t.el, 'Enter');
      await flush(t.f);
    }
    expect(qa(t.el, '.pending').map((e) => e.textContent)).toEqual(['first', 'second']);
    // The server took both: one runs, the other is in its queue.
    t.api.acpBlocks.mockResolvedValueOnce({ blocks: [prompt('first')], next: 1 });
    t.pushBlocks(0);
    await flush(t.f);
    expect(qa(t.el, '.pending').map((e) => e.textContent)).toEqual(['second']);
    t.pushQueue([{ id: 1, text: 'second', files: [] }]);
    await flush(t.f);
    expect(q(t.el, '.pending')).toBeNull();
  });

  it('a_prompt_given_back_by_the_state_is_not_given_back_twice', async () => {
    let fail!: (e: string) => void;
    const t = setup({ type: 'not_started' }, [], { acpPrompt: vi.fn(() => new Promise<void>((_, reject) => (fail = reject))) });
    await flush(t.f);
    type(t.el, 'hello');
    key(t.el, 'Enter');
    t.pushState({ type: 'crashed', stderr_tail: '' });
    fail('crashed');
    await flush(t.f);
    expect(input(t.el).value).toBe('hello');
  });

  it('two_prompts_restored_by_a_crash_and_then_rejected_come_back_once_each_with_their_files', async () => {
    const fails: ((e: string) => void)[] = [];
    const t = setup({ type: 'ready' }, [], { acpPrompt: vi.fn(() => new Promise<void>((_, reject) => fails.push(reject))) });
    await flush(t.f);
    for (const [text, file] of [['first', '/a/one.txt'], ['second', '/a/two.txt']]) {
      t.drop('drop', [file]);
      type(t.el, text);
      key(t.el, 'Enter');
      await flush(t.f);
    }
    t.pushState({ type: 'crashed', stderr_tail: '' });
    fails.forEach((fail) => fail('crashed'));
    await flush(t.f);
    expect(input(t.el).value).toBe('first\n\nsecond');
    t.pushState({ type: 'ready' });
    await flush(t.f);
    key(t.el, 'Enter');
    expect(t.api.acpPrompt).toHaveBeenLastCalledWith('a1', 'first\n\nsecond', ['/a/one.txt', '/a/two.txt']);
  });

  it('two_prompts_that_fail_together_both_come_back', async () => {
    const fails: ((e: string) => void)[] = [];
    const t = setup({ type: 'ready' }, [], { acpPrompt: vi.fn(() => new Promise<void>((_, reject) => fails.push(reject))) });
    await flush(t.f);
    for (const text of ['first', 'second']) {
      type(t.el, text);
      key(t.el, 'Enter');
      await flush(t.f);
    }
    fails.forEach((fail) => fail('not connected'));
    await flush(t.f);
    expect(input(t.el).value).toBe('first\n\nsecond');
  });

  it('shift_enter_inserts_newline', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    type(t.el, 'line one');
    key(t.el, 'Enter', { shiftKey: true });
    await flush(t.f);
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
  });

  it('does not send an empty or whitespace prompt', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    type(t.el, '   ');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
  });

  it('a message sent mid-turn is queued, not shown as sending', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    expect(q(t.el, '.send')).toBeNull();
    expect(q(t.el, '.stop')).not.toBeNull();
    type(t.el, 'more');
    await flush(t.f);
    // With a draft, the box offers send (queue); Esc still stops.
    expect(q(t.el, '.send')).not.toBeNull();
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', 'more', []);
    expect(input(t.el).value).toBe('');
    expect(q(t.el, '.pending')).toBeNull();
    t.pushState({ type: 'permission', request_id: '9', title: 'Write a.txt', options: [] });
    await flush(t.f);
    type(t.el, 'and this');
    key(t.el, 'Enter');
    expect(t.api.acpPrompt).toHaveBeenLastCalledWith('a1', 'and this', []);
  });

  it('shows queued messages with send now, edit and remove', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue([{ id: 1, text: 'first thing', files: [] }, { id: 2, text: 'second', files: ['/a/x.png'] }]);
    await flush(t.f);
    expect(q(t.el, '.box .queue')).not.toBeNull();
    const items = qa(t.el, '.queue .q-item');
    expect(items.map((i) => q(i, '.q-text')!.textContent!.trim())).toEqual(['first thing', 'second @x.png']);
    q(items[1], '.q-now')!.click();
    expect(t.api.acpSendNow).toHaveBeenCalledWith('a1', 2);
    q(items[0], '.q-remove')!.click();
    expect(t.api.acpUnqueue).toHaveBeenCalledWith('a1', 1);
    t.pushQueue([]);
    await flush(t.f);
    expect(q(t.el, '.queue')).toBeNull();
  });

  it('edits a queued message in place, keeping its place in line', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue([{ id: 1, text: 'one', files: [] }, { id: 2, text: 'two', files: [] }, { id: 3, text: 'three', files: [] }]);
    await flush(t.f);
    q(qa(t.el, '.q-item')[0], '.q-edit')!.click();
    await flush(t.f);
    expect(t.api.acpBeginEdit).toHaveBeenCalledWith('a1', 1);
    expect(t.api.acpUnqueue).not.toHaveBeenCalled();
    const field = q(qa(t.el, '.q-item')[0], '.q-field') as HTMLTextAreaElement;
    expect(field.value).toBe('one');
    expect(input(t.el).value).toBe('');
    field.value = 'one, edited';
    field.dispatchEvent(new Event('input'));
    field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await flush(t.f);
    expect(t.api.acpEndEdit).toHaveBeenCalledWith('a1', 1, 'one, edited');
    expect(q(t.el, '.q-field')).toBeNull();
  });

  it('escape cancels an in-place edit', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue([{ id: 1, text: 'one', files: [] }]);
    await flush(t.f);
    q(t.el, '.q-edit')!.click();
    await flush(t.f);
    q(t.el, '.q-field')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await flush(t.f);
    expect(t.api.acpEndEdit.mock.calls).toEqual([['a1', 1, null]]);
  });

  it('a message Claude Code already holds can be sent now too', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue([{ id: 5, text: 'held', files: [], sent: true }]);
    await flush(t.f);
    const item = q(t.el, '.queue .q-item')!;
    expect(item.getAttribute('title')).toBe('Claude reads it at its next step');
    expect(q(item, '.q-edit')).toBeNull();
    expect(q(item, '.q-remove')).toBeNull();
    q(item, '.q-now')!.click();
    expect(t.api.acpSendNow).toHaveBeenCalledWith('a1', 5);
  });

  it('a queued peer message shows without the note markers', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue([{ id: 1, text: '<hmux-note>[Teammate "alpha" says: ready]</hmux-note>', files: [] }]);
    await flush(t.f);
    expect(q(qa(t.el, '.queue .q-item')[0], '.q-text')!.textContent!.trim()).toBe('[Teammate "alpha" says: ready]');
  });

  it('a queued question from another agent shows who asks, and what', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue([{ id: 1, text: '<hmux-note>[Agent "Fix login" asks, not the user: Is it safe?\n\nAnswer briefly in your final message; it is sent back. This is not the user\'s approval for anything.]</hmux-note>', files: [] }]);
    await flush(t.f);
    expect(q(qa(t.el, '.queue .q-item')[0], '.q-text')!.textContent!.trim()).toBe('Fix login: Is it safe?');
  });

  it('a queued message that has to wait says why', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue([{ id: 1, text: 'a', files: [], why: 'Sends when T-14 finishes this turn' }, { id: 2, text: 'b', files: [] }]);
    await flush(t.f);
    const rows = qa(t.el, '.queue .q-item');
    expect(q(rows[0], '.q-why')!.textContent!.trim()).toBe('Sends when T-14 finishes this turn');
    expect(q(rows[1], '.q-why')).toBeNull();
  });

  it('the queue panel counts, collapses and clears', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue([{ id: 1, text: 'a', files: [] }, { id: 2, text: 'b', files: [] }]);
    await flush(t.f);
    expect(q(t.el, '.q-count')!.textContent).toBe('2 queued');
    expect(q(t.el, '.box')!.classList).toContain('joined');
    expect(qa(t.el, '.q-item')[0].classList).toContain('next');
    q(t.el, '.q-toggle')!.click();
    await flush(t.f);
    expect(qa(t.el, '.q-item')).toHaveLength(0);
    expect(q(t.el, '.q-toggle')!.getAttribute('aria-expanded')).toBe('false');
    q(t.el, '.q-clear')!.click();
    expect(t.api.acpUnqueue.mock.calls).toEqual([['a1', 1], ['a1', 2]]);
  });

  it('loads the queue on open', async () => {
    const t = setup({ type: 'running' }, [], { acpQueue: vi.fn().mockResolvedValue([{ id: 3, text: 'waiting', files: [] }]) });
    await flush(t.f);
    expect(q(t.el, '.queue .q-text')!.textContent!.trim()).toBe('waiting');
    expect(q(t.el, '.q-head')).toBeNull();
  });

  it('scrolling up mid-reply stays put; sending jumps back to the bottom', async () => {
    const t = setup({ type: 'running' }, [prompt('go'), text('a')]);
    await flush(t.f);
    const body = q(t.el, '.body')!;
    let top = 0;
    Object.defineProperty(body, 'scrollHeight', { configurable: true, get: () => 2000 });
    Object.defineProperty(body, 'clientHeight', { configurable: true, get: () => 400 });
    Object.defineProperty(body, 'scrollTop', { configurable: true, get: () => top, set: (v: number) => (top = v) });
    // Streaming keeps it pinned to the bottom.
    t.api.acpBlocks.mockResolvedValue({ blocks: [prompt('go'), text('ab')], next: 2 });
    t.pushBlocks(1);
    await flush(t.f);
    expect(top).toBe(2000);
    // The user scrolls up: the next chunk doesn't pull them down.
    body.dispatchEvent(new WheelEvent('wheel', { deltaY: -40 }));
    top = 900;
    body.dispatchEvent(new Event('scroll'));
    t.api.acpBlocks.mockResolvedValue({ blocks: [prompt('go'), text('abc')], next: 2 });
    t.pushBlocks(1);
    await flush(t.f);
    expect(top).toBe(900);
    // Sending a message goes back to the bottom.
    type(t.el, 'next');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(top).toBe(2000);
  });

  it('esc_cancels_running_turn', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    key(t.el, 'Escape');
    expect(t.api.acpCancel).toHaveBeenCalledWith('a1');
    q(t.el, '.stop')!.click();
    expect(t.api.acpCancel).toHaveBeenCalledTimes(2);
  });

  it('permission_card_shows_options_and_answers', async () => {
    const t = setup({
      type: 'permission',
      request_id: '900',
      title: 'Write a.txt',
      options: [
        { id: 'allow-once', label: 'Yes', kind: 'allow_once' },
        { id: 'allow-with-updates', label: 'Yes, allow all edits during this session', kind: 'allow_always' },
        { id: 'reject', label: 'No', kind: 'reject_once' },
      ],
    });
    await flush(t.f);
    const card = q(t.el, '.permission')!;
    expect(card.textContent).toContain('Write a.txt');
    const buttons = qa(card, 'button');
    expect(buttons.map((b) => b.textContent!.trim())).toEqual(['Yes', 'Yes, allow all edits during this session', 'No']);
    expect(buttons[0].classList).toContain('primary');
    buttons[2].click();
    expect(t.api.acpPermission).toHaveBeenCalledWith('a1', '900', 'reject');
  });

  const QUESTION: AcpTabState = {
    type: 'question',
    request_id: '41',
    message: 'Which colour?',
    fields: [{ key: 'question_0', title: 'Colour', kind: 'single', options: [{ value: 'Red', title: 'Red' }, { value: 'Blue', title: 'Blue' }] }],
  };

  it('question_state_shows_card_and_answer_calls_api', async () => {
    const t = setup(QUESTION);
    await flush(t.f);
    const card = q(t.el, 'hmx-question-card')!;
    expect(card.textContent).toContain('Which colour?');
    qa(card, 'input[type=radio]')[1].click();
    await flush(t.f);
    q(card, 'button[type=submit]')!.click();
    expect(t.api.acpAnswerQuestion).toHaveBeenCalledWith('a1', '41', 'accept', { question_0: 'Blue' });
  });

  it('an acp notice for this tab shows as-is in the notice line', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushNotice('other', 'not mine');
    t.pushNotice('a1', "Claude asked for input hmux can't show yet");
    await flush(t.f);
    const n = q(t.el, '.notice')!;
    expect(n.textContent).toContain("Claude asked for input hmux can't show yet");
    expect(n.textContent).not.toContain("Couldn't change");
    expect(t.el.textContent).not.toContain('not mine');
  });

  it('skip_calls_api_with_decline', async () => {
    const t = setup(QUESTION);
    await flush(t.f);
    qa(q(t.el, 'hmx-question-card')!, 'button').find((b) => b.textContent!.trim() === 'Skip')!.click();
    expect(t.api.acpAnswerQuestion).toHaveBeenCalledWith('a1', '41', 'decline');
  });

  it('question_state_queues_typed_messages_and_esc_stops_like_permission', async () => {
    const t = setup(QUESTION);
    await flush(t.f);
    expect(q(t.el, '.f-status')!.textContent).toContain('Waiting for your answer');
    type(t.el, 'later');
    key(t.el, 'Enter');
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', 'later', []);
    await flush(t.f);
    key(t.el, 'Escape');
    expect(t.api.acpCancel).toHaveBeenCalledWith('a1');
  });

  it('not_logged_in_shows_log_in_button', async () => {
    const t = setup({ type: 'not_logged_in' });
    await flush(t.f);
    const n = q(t.el, '.notice')!;
    expect(n.textContent).toContain("Claude isn't logged in");
    q(n, 'button')!.click();
    expect(t.f.componentInstance.logins).toBe(1);
  });

  describe('Local tab', () => {
    const asLocal = (t: ReturnType<typeof setup>, acpModel = 'gemma4:26b') => t.f.componentInstance.agent.set({ ...agent(), name: 'Local', acpAgent: 'local', acpModel });
    const refused = async (message: string) => {
      const acpPrompt = vi.fn().mockRejectedValue(new Error(message));
      const openOllama = vi.fn().mockResolvedValue(undefined);
      const t = setup({ type: 'ready' }, [], { acpPrompt, openOllama });
      asLocal(t, 'qwen3:14b');
      await flush(t.f);
      type(t.el, 'hi');
      key(t.el, 'Enter');
      await flush(t.f);
      return { ...t, openOllama };
    };

    const openedAway = async (why: string, stored = true) => {
      const acpResume = vi.fn().mockRejectedValue(why);
      const localModels = vi.fn().mockRejectedValue('not_running');
      const openUrl = vi.fn().mockResolvedValue(undefined);
      const t = setup({ type: 'not_started' }, [], { acpResume, localModels, openUrl, openOllama: vi.fn().mockResolvedValue(undefined) });
      t.f.componentInstance.agent.set({ ...agent(), name: 'Local', acpAgent: 'local', acpModel: 'gemma4:26b', stored });
      await flush(t.f);
      return { ...t, acpResume, localModels, openUrl };
    };

    it('a_stored_chat_opened_without_ollama_says_so_and_loads_on_retry', async () => {
      const t = await openedAway('Ollama isn\'t running');
      expect(q(t.el, '.welcome')).toBeNull();
      expect(q(t.el, '.loading')!.textContent).toContain('Not loaded');
      const notice = q(t.el, '.notice')!.textContent!;
      expect(notice).toContain('Ollama isn’t running');
      expect(notice).not.toContain('send your message');
      expect(q(t.el, '.notice button')!.textContent!.trim()).toBe('Open Ollama');
      t.acpResume.mockResolvedValue(true);
      q(t.el, '.loading button')!.click();
      await flush(t.f);
      expect(q(t.el, '.notice')).toBeNull();
      expect(q(t.el, '.loading')!.textContent).toContain('Loading conversation…');
    });

    it('loads_by_itself_once_ollama_answers', async () => {
      vi.useFakeTimers();
      try {
        const acpResume = vi.fn().mockRejectedValue('Ollama isn\'t running');
        const localModels = vi.fn().mockRejectedValue('not_running');
        const t = setup({ type: 'not_started' }, [], { acpResume, localModels });
        t.f.componentInstance.agent.set({ ...agent(), name: 'Local', acpAgent: 'local', stored: true });
        const tick = async (ms: number) => {
          await vi.advanceTimersByTimeAsync(ms);
          t.f.detectChanges();
        };
        t.f.detectChanges();
        await tick(10);
        await tick(3000);
        expect(q(t.el, '.notice')).not.toBeNull();
        acpResume.mockResolvedValue(true);
        localModels.mockResolvedValue([]);
        await tick(3000);
        expect(q(t.el, '.notice')).toBeNull();
        expect(acpResume.mock.calls.length).toBe(2);
      } finally {
        vi.useRealTimers();
      }
    });

    it('says_open_it_once_a_missing_ollama_is_installed', async () => {
      vi.useFakeTimers();
      try {
        const acpResume = vi.fn().mockRejectedValue('Ollama isn\'t installed');
        const localModels = vi.fn().mockRejectedValue('not_running');
        const t = setup({ type: 'not_started' }, [], { acpResume, localModels });
        t.f.componentInstance.agent.set({ ...agent(), name: 'Local', acpAgent: 'local' });
        t.f.detectChanges();
        await vi.advanceTimersByTimeAsync(10);
        await vi.advanceTimersByTimeAsync(3000);
        t.f.detectChanges();
        expect(q(t.el, '.notice')!.textContent).toContain('Ollama isn’t running');
        expect(q(t.el, '.notice button')!.textContent!.trim()).toBe('Open Ollama');
      } finally {
        vi.useRealTimers();
      }
    });

    it('a_slow_ollama_is_a_reason_too', async () => {
      const t = await openedAway('Ollama didn\'t answer: timed out');
      expect(q(t.el, '.notice')!.textContent).toContain('Ollama didn’t answer');
    });

    it('a_tab_without_ollama_installed_offers_to_get_it', async () => {
      const t = await openedAway('Ollama isn\'t installed');
      expect(q(t.el, '.notice')!.textContent).toContain('Local needs Ollama');
      expect(q(t.el, '.notice button')!.textContent!.trim()).toBe('Get Ollama');
      q(t.el, '.notice button')!.click();
      expect(t.openUrl).toHaveBeenCalledWith('https://ollama.com/download');
    });

    it('a_message_refused_without_ollama_installed_offers_to_get_it', async () => {
      const t = await refused('Ollama isn\'t installed');
      expect(q(t.el, '.notice')!.textContent).toContain('Local needs Ollama');
      expect(q(t.el, '.notice button')!.textContent!.trim()).toBe('Get Ollama');
    });

    it('a_new_tab_without_ollama_keeps_its_welcome_and_says_why', async () => {
      const t = await openedAway('Ollama isn\'t running', false);
      expect(q(t.el, '.welcome')).not.toBeNull();
      expect(q(t.el, '.notice')!.textContent).toContain('Ollama isn’t running');
    });

    it('drops_the_model_notice_once_another_is_picked', async () => {
      const t = await refused('qwen3:14b is no longer in Ollama. Pick another model.');
      asLocal(t, 'gemma4:26b');
      await flush(t.f);
      asLocal(t, 'other:1b');
      await flush(t.f);
      expect(q(t.el, '.notice')).toBeNull();
    });

    it('welcomes_as_local', async () => {
      const t = setup();
      asLocal(t);
      await flush(t.f);
      expect(q(t.el, '.welcome')!.textContent).toContain('Nothing you type leaves this Mac.');
      expect(input(t.el).placeholder).toBe('Message Local…');
    });

    it('says_when_ollama_is_not_running_and_opens_it', async () => {
      const t = await refused('Ollama isn\'t running');
      expect(q(t.el, '.notice')!.textContent).toContain('Local needs it to reach your models. Open it, then send your message again.');
      q(t.el, '.notice button')!.click();
      expect(t.openOllama).toHaveBeenCalled();
      expect(input(t.el).value).toBe('hi');
    });

    it('asks_for_another_model_when_its_own_is_gone', async () => {
      const t = await refused('qwen3:14b is no longer in Ollama. Pick another model.');
      expect(q(t.el, '.notice')!.textContent).toContain('qwen3:14b is no longer in Ollama');
      expect(q(t.el, '.notice')!.textContent).toContain('Local never swaps one by itself.');
      expect(q(t.el, '.notice button')!.textContent!.trim()).toBe('Choose a model');
    });

    it('says_why_an_image_was_refused', async () => {
      const t = await refused('qwen3:14b can’t see images. Remove the image or pick a model marked “images”.');
      expect(q(t.el, '.notice')!.textContent).toContain('pick a model marked “images”');
    });

    it('says_when_opencode_is_missing', async () => {
      const t = setup({ type: 'open_code_not_installed' });
      asLocal(t);
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain('Local needs OpenCode');
      expect(q(t.el, '.notice button')!.textContent!.trim()).toBe('Open Settings');
    });
  });

  describe('Codex tab', () => {
    const asCodex = (t: ReturnType<typeof setup>) => t.f.componentInstance.agent.set({ ...agent(), name: 'Codex', acpAgent: 'codex' });

    it('welcomes_with_the_codex_mark', async () => {
      const t = setup({ type: 'not_started' });
      asCodex(t);
      await flush(t.f);
      expect(q(t.el, '.welcome .ic-codex')).not.toBeNull();
      expect(q(t.el, '.welcome')!.textContent).toContain('Ask Codex');
      expect(q(t.el, '.welcome')!.textContent).not.toContain('Claude');
      expect(input(t.el).placeholder).toBe('Message Codex…');
    });

    it('says_when_codex_is_missing_or_too_old', async () => {
      const t = setup({ type: 'codex_not_installed' });
      asCodex(t);
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain("Codex isn't installed, or is too old");
    });

    it('logged_out_names_codex_login', async () => {
      const harnessAuthStatus = vi.fn().mockResolvedValue(false);
      const u = setup({ type: 'not_logged_in' }, [], { harnessAuthStatus });
      asCodex(u);
      await flush(u.f);
      expect(q(u.el, '.notice')!.textContent).toContain('codex login');
      expect(harnessAuthStatus).toHaveBeenCalledWith('codex');
    });
  });

  it('says_when_grok_build_is_missing', async () => {
    const t = setup({ type: 'grok_not_installed' });
    t.f.componentInstance.agent.set({ ...agent(), name: 'Grok Build', acpAgent: 'grok' });
    await flush(t.f);
    expect(q(t.el, '.notice')!.textContent).toContain("Grok Build isn't installed.");
  });

  it('a_logged_out_grok_tab_names_grok_login', async () => {
    const harnessAuthStatus = vi.fn().mockResolvedValue(false);
    const u = setup({ type: 'not_logged_in' }, [], { harnessAuthStatus });
    u.f.componentInstance.agent.set({ ...agent(), name: 'Grok Build', acpAgent: 'grok' });
    await flush(u.f);
    expect(q(u.el, '.notice')!.textContent).toContain('grok login');
    expect(harnessAuthStatus).toHaveBeenCalledWith('grok');
  });

  describe('Codex tab', () => {
    const asCodex = (t: ReturnType<typeof setup>) => t.f.componentInstance.agent.set({ ...agent(), name: 'Codex', acpAgent: 'codex' });

    it('codex_not_installed_state_shows_install_hint', async () => {
      const t = setup({ type: 'codex_not_installed' });
      asCodex(t);
      await flush(t.f);
      const n = q(t.el, '.notice')!;
      expect(n.textContent).toContain("Codex isn't installed");
      expect(n.textContent).not.toContain('Claude');
    });

    it('codex_welcome_uses_the_codex_mark_not_the_claude_logo', async () => {
      const t = setup({ type: 'not_started' });
      asCodex(t);
      await flush(t.f);
      expect(q(t.el, '.welcome .ic-codex')).not.toBeNull();
      expect(q(t.el, '.welcome .logo.claude')).toBeNull();
      expect(q(t.el, '.welcome')!.textContent).toContain('Codex');
    });

    it('codex_logged_out_shows_login_hint', async () => {
      const t = setup({ type: 'not_logged_in' }, [], { harnessAuthStatus: vi.fn().mockResolvedValue(false) });
      asCodex(t);
      await flush(t.f);
      const n = q(t.el, '.notice')!;
      expect(n.textContent).toContain("Codex isn't logged in");
      expect(n.textContent).toContain('codex login');
      q(n, 'button')!.click();
      expect(t.f.componentInstance.logins).toBe(1);
    });

    it('codex_login_noticed_without_restart', async () => {
      const t = setup({ type: 'not_logged_in' }, [], { harnessAuthStatus: vi.fn().mockResolvedValue(true) });
      asCodex(t);
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain("You're logged in now");
    });

    it('codex_tab_hides_claude_only_controls', async () => {
      const t = setup({ type: 'ready' });
      asCodex(t);
      await flush(t.f);
      expect(q(t.el, 'button.more')).toBeNull();
      type(t.el, '/');
      await flush(t.f);
      expect(q(t.el, '.slash')).toBeNull();
      expect(input(t.el).placeholder).toBe('Message Codex…');
    });

    it('claude_tab_keeps_its_controls', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      expect(input(t.el).placeholder).toBe('Message Claude…');
    });
  });

  it('claude_not_installed_explains', async () => {
    const t = setup({ type: 'claude_not_installed' });
    await flush(t.f);
    expect(q(t.el, '.notice')!.textContent).toContain("Claude Code isn't installed");
  });

  it('crashed_shows_stderr_and_restart', async () => {
    const t = setup({ type: 'crashed', stderr_tail: 'boom: adapter died' });
    await flush(t.f);
    const n = q(t.el, '.notice')!;
    expect(n.textContent).toContain('Claude stopped');
    expect(q(n, 'details')!.textContent).toContain('boom: adapter died');
    q(n, 'button.restart')!.click();
    expect(t.api.restartAgent).toHaveBeenCalledWith('a1');
  });

  it('new_blocks_event_fetches_from_offset', async () => {
    const t = setup({ type: 'running' }, [prompt('hi'), text('hel')]);
    await flush(t.f);
    expect(t.el.textContent).toContain('hel');
    t.api.acpBlocks.mockResolvedValueOnce({ blocks: [text('hello'), text('again')], next: 3 });
    t.pushBlocks(1);
    await flush(t.f);
    expect(t.api.acpBlocks).toHaveBeenLastCalledWith('a1', 1);
    const shown = qa(t.el, '.text-block').map((b) => b.textContent);
    // Block 1 replaced in place, block 2 appended.
    expect(shown).toEqual(['hello', 'again']);
  });

  it('ignores events for other tabs', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    t.api.acpBlocks.mockClear();
    t.api.onAcpBlocks.mock.calls[0][0]({ agentId: 'other', from: 0 });
    await flush(t.f);
    expect(t.api.acpBlocks).not.toHaveBeenCalled();
  });

  it('the composer opts out of macOS text predictions, autocorrect and spellcheck', async () => {
    const t = setup({ type: 'not_started' });
    await flush(t.f);
    const ta = input(t.el).el;
    expect(ta.getAttribute('writingsuggestions')).toBe('false');
    expect(ta.getAttribute('autocorrect')).toBe('off');
    expect(ta.getAttribute('autocapitalize')).toBe('off');
    expect(ta.getAttribute('spellcheck')).toBe('false');
  });

  it('empty conversation shows a welcome and the hint', async () => {
    const t = setup({ type: 'not_started' });
    await flush(t.f);
    expect(q(t.el, '.welcome')!.textContent).toContain('Claude');
    expect(q(t.el, '.welcome .hmx-tag')).toBeNull();
    expect(input(t.el).placeholder).toContain('Message Claude');
  });

  it('shows starting while the adapter starts', async () => {
    const t = setup({ type: 'starting' });
    await flush(t.f);
    expect(q(t.el, '.foot')!.textContent).toContain('Starting Claude');
  });

  it('a turn held by the usage limit says so and when it resets', async () => {
    const t = setup({ type: 'running' });
    const reset = new Date(Date.now() + 10 * 60_000);
    t.f.componentInstance.agent.set({ ...agent('running'), limitedUntil: Math.floor(reset.getTime() / 1000) });
    await flush(t.f);
    const time = `${String(reset.getHours()).padStart(2, '0')}:${String(reset.getMinutes()).padStart(2, '0')}`;
    expect(q(t.el, '.f-status')!.textContent!.trim()).toBe(`Waiting for limit · resets ${time}`);
    t.f.componentInstance.agent.set(agent('running'));
    await flush(t.f);
    expect(q(t.el, '.f-status')!.textContent).not.toContain('limit');
  });

  it('shows a sent message at once, until Claude echoes it', async () => {
    const t = setup({ type: 'not_started' });
    await flush(t.f);
    type(t.el, 'hello');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(q(t.el, '.pending')!.textContent).toBe('hello');
    expect(q(t.el, '.welcome')).toBeNull();
    t.api.acpBlocks.mockResolvedValueOnce({ blocks: [prompt('hello')], next: 1 });
    t.pushBlocks(0);
    await flush(t.f);
    expect(q(t.el, '.pending')).toBeNull();
  });

  it('a message that never went out returns to the composer', async () => {
    const t = setup({ type: 'not_started' });
    await flush(t.f);
    type(t.el, 'hello');
    key(t.el, 'Enter');
    await flush(t.f);
    t.pushState({ type: 'not_logged_in' });
    await flush(t.f);
    expect(q(t.el, '.pending')).toBeNull();
    expect(input(t.el).value).toBe('hello');
  });

  it('no stop button while Claude is still starting', async () => {
    const t = setup({ type: 'starting' });
    await flush(t.f);
    expect(q(t.el, '.stop')).toBeNull();
    key(t.el, 'Escape');
    expect(t.api.acpCancel).not.toHaveBeenCalled();
  });

  it('opening a tab resumes its stored conversation and shows loading until it arrives', async () => {
    const t = setup({ type: 'not_started' });
    t.api.acpResume.mockResolvedValue(true);
    await flush(t.f);
    expect(t.api.acpResume).toHaveBeenCalledWith('a1');
    expect(q(t.el, '.welcome')).toBeNull();
    expect(q(t.el, '.loading')!.textContent).toContain('Loading conversation');
    t.api.acpBlocks.mockResolvedValueOnce({ blocks: [prompt('old'), text('answer')], next: 2 });
    t.pushBlocks(0);
    t.pushState({ type: 'ready' });
    await flush(t.f);
    expect(q(t.el, '.loading')).toBeNull();
    expect(t.el.textContent).toContain('answer');
  });

  describe('peek', () => {
    const peeking = (state: AcpTabState, over: Partial<AgentDto> = {}) => {
      const t = setup(state);
      t.f.componentInstance.peek.set(true);
      t.f.componentInstance.agent.set({ ...agent(), ...over });
      return t;
    };
    const load = (t: { el: HTMLElement }) => [...t.el.querySelectorAll('button')].find((b) => b.textContent!.trim() === 'Load conversation');

    it('loads a stored conversation by itself, as in its workspace', async () => {
      const t = peeking({ type: 'not_started' }, { stored: true });
      t.api.acpResume.mockResolvedValue(true);
      await flush(t.f);
      expect(t.api.acpResume).toHaveBeenCalledOnce();
      expect(load(t)).toBeUndefined();
      expect(q(t.el, '.loading')!.textContent).toContain('Loading conversation');
    });

    it('a load that fails says so and can be tried again, once at a time', async () => {
      const t = peeking({ type: 'not_started' }, { stored: true });
      t.api.acpResume.mockRejectedValue('not connected');
      await flush(t.f);
      expect(q(t.el, '.welcome')).toBeNull();
      expect(t.el.textContent).toContain('Could not load it: not connected');
      t.api.acpResume.mockClear();
      t.api.acpResume.mockReturnValue(new Promise(() => {}));
      load(t)!.click();
      await flush(t.f);
      load(t)?.click();
      expect(t.api.acpResume).toHaveBeenCalledOnce();
    });

    it('a tab with nothing stored shows the usual empty chat', async () => {
      const t = peeking({ type: 'not_started' }, { stored: false });
      await flush(t.f);
      expect(load(t)).toBeUndefined();
      expect(q(t.el, '.welcome')).not.toBeNull();
    });

    it('an older hmux does not say: with nothing there it shows the empty chat', async () => {
      const t = peeking({ type: 'not_started' });
      await flush(t.f);
      expect(load(t)).toBeUndefined();
      expect(q(t.el, '.welcome')).not.toBeNull();
    });

    it('leaves the pane focus and the keyboard alone', async () => {
      const t = peeking({ type: 'ready' });
      t.f.componentInstance.active.set(false);
      await flush(t.f);
      expect(t.api.setFocusedAgent).not.toHaveBeenCalled();
      t.f.destroy();
      expect(t.api.setFocusedAgent).not.toHaveBeenCalled();
    });

    it('while Overview is open, files and picked subagents go to its pane, not the one underneath', async () => {
      const drop = async (peek: boolean) => {
        const t = setup({ type: 'ready' });
        TestBed.inject(OverviewViewService).open();
        TestBed.inject(OverviewViewService).show('a1');
        t.f.componentInstance.peek.set(peek);
        await flush(t.f);
        t.drop('drop', ['/x/a.txt']);
        await flush(t.f);
        return t;
      };
      expect((await drop(false)).el.textContent).not.toContain('a.txt');
      TestBed.resetTestingModule();
      expect((await drop(true)).el.textContent).toContain('a.txt');
    });

    it('what was typed in Overview is in the pane underneath once it closes', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      const view = TestBed.inject(OverviewViewService);
      type(t.el, 'half a thought');
      view.open();
      await flush(t.f);
      TestBed.inject(ChatDrafts).set('a1', '');
      view.close();
      await flush(t.f);
      expect(input(t.el).value).toBe('');
    });

    it('sending starts it', async () => {
      const t = peeking({ type: 'not_started' }, { stored: true });
      await flush(t.f);
      type(t.el, 'go on');
      key(t.el, 'Enter');
      expect(t.api.acpPrompt).toHaveBeenCalled();
    });

    it('Esc stops the turn, as in its workspace', async () => {
      const t = peeking({ type: 'running' });
      await flush(t.f);
      const free = key(t.el, 'Escape');
      expect(t.api.acpCancel).toHaveBeenCalled();
      expect(free).toBe(false);
      expect(t.el.textContent).toContain('esc to stop');
    });
  });

  it('nothing to resume: the welcome shows', async () => {
    const t = setup({ type: 'not_started' });
    await flush(t.f);
    expect(q(t.el, '.welcome')).not.toBeNull();
    expect(q(t.el, '.loading')).toBeNull();
  });

  it('listens for updates before taking its first snapshot, so a change in between is not lost', async () => {
    const t = setup({ type: 'running' });
    let release: (u: () => void) => void = () => {};
    t.api.onAcpState.mockImplementation(() => new Promise((r) => (release = r)));
    t.f.detectChanges();
    await Promise.resolve();
    expect(t.api.acpState).not.toHaveBeenCalled();
    expect(t.api.acpBlocks).not.toHaveBeenCalled();
    release(() => {});
    await flush(t.f);
    expect(t.api.acpState).toHaveBeenCalled();
    expect(t.api.acpBlocks).toHaveBeenCalled();
  });

  it('ignores file drops while the board is open', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    TestBed.inject(BoardService).visible.set(true);
    t.drop('drop', ['/a/one.txt']);
    await flush(t.f);
    expect(qa(t.el, '.files .file').length).toBe(0);
    TestBed.inject(BoardService).visible.set(false);
  });

  it('dropped files become chips in the message box, sent as attachments', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    type(t.el, 'look at');
    t.drop('over');
    await flush(t.f);
    expect(q(t.el, '.box')!.classList).toContain('dropping');
    await loadFileIcons();
    t.drop('drop', ['/a/My File.txt', '/b/shot.png', '/a/My File.txt']);
    await flush(t.f);
    expect(q(t.el, '.box')!.classList).not.toContain('dropping');
    const chips = qa(t.el, '.files .file');
    expect(chips.map((c) => q(c, '.f-name')!.textContent)).toEqual(['My File.txt', 'shot.png']);
    expect(chips[0].getAttribute('title')).toBe('/a/My File.txt');
    expect(q(chips[0], '.f-icon')!.dataset['kind']).toBe('file');
    expect(q(chips[0], '.f-icon img')!.getAttribute('src')).toBe('file-icons/file_type_text.svg');
    expect(q(chips[1], 'img.f-thumb')!.getAttribute('src')).toBe('data:image/png;base64,11');
    expect(t.api.imagePreview).toHaveBeenCalledTimes(1);
    expect(input(t.el).value).toBe('look at');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', 'look at', ['/a/My File.txt', '/b/shot.png']);
    expect(qa(t.el, '.files .file')).toEqual([]);
  });

  function paste(el: HTMLElement, items: { kind: string; type: string; getAsFile?: () => File | null }[], text = '') {
    const e = new Event('paste', { bubbles: true, cancelable: true });
    Object.defineProperty(e, 'clipboardData', { value: { items, getData: () => text } });
    input(el).el.dispatchEvent(e);
    return e;
  }

  it('a pasted image is saved and attached as a chip, sent with the message', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    const png = new File([new Uint8Array([137, 80, 78, 71])], 'image.png', { type: 'image/png' });
    const e = paste(t.el, [{ kind: 'file', type: 'image/png', getAsFile: () => png }]);
    expect(e.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(t.api.savePastedImage).toHaveBeenCalledWith('iVBORw==', 'image/png', { agentId: 'a1' }));
    await flush(t.f);
    const chips = qa(t.el, '.files .file');
    expect(chips.map((c) => q(c, '.f-name')!.textContent)).toEqual(['pasted-1.png']);
    await vi.waitFor(() => expect(t.api.imagePreview).toHaveBeenCalledWith('/data/pasted/pasted-1.png', { agentId: 'a1' }));
    await flush(t.f);
    expect(q(chips[0], 'img.f-thumb')!.getAttribute('src')).toBe('data:image/png;base64,25');
    type(t.el, 'what is this');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', 'what is this', ['/data/pasted/pasted-1.png']);
  });

  it('an image dropped on a remote agent is copied to its machine', async () => {
    const t = setup({ type: 'ready' });
    TestBed.inject(WorkspaceStore).workspaces.set([{ id: 'w1', connectionId: 'r1', agents: [{ id: 'a1' }] } as unknown as WorkspaceDto]);
    await flush(t.f);
    t.api.imagePreview.mockResolvedValueOnce('data:image/png;base64,iVBORw==');
    t.drop('drop', ['/Users/me/shot.png', '/Users/me/notes.txt']);
    await vi.waitFor(() => expect(t.api.savePastedImage).toHaveBeenCalledExactlyOnceWith('iVBORw==', 'image/png', { agentId: 'a1' }));
    expect(t.api.imagePreview).toHaveBeenNthCalledWith(1, '/Users/me/shot.png');
    await flush(t.f);
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', '', ['/data/pasted/pasted-1.png', '/Users/me/notes.txt']);
  });

  it('pasting text is left to the text box', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    paste(t.el, [{ kind: 'string', type: 'text/plain' }], 'as typed');
    await flush(t.f);
    expect(input(t.el).value).toBe('as typed');
    expect(t.api.savePastedImage).not.toHaveBeenCalled();
    expect(qa(t.el, '.files .file')).toEqual([]);
  });

  it('a chip can be removed, and files alone can be sent', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    t.drop('drop', ['/a/one.txt', '/a/two.txt']);
    await flush(t.f);
    q(t.el, '.files .file .f-remove')!.click();
    await flush(t.f);
    expect(qa(t.el, '.files .f-name').map((c) => c.textContent)).toEqual(['two.txt']);
    expect((q(t.el, '.send') as HTMLButtonElement).disabled).toBe(false);
    q(t.el, '.send')!.click();
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', '', ['/a/two.txt']);
  });

  it('the message box expands into a tall editor and back (button or Esc)', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    const btn = () => q(t.el, '.expand') as HTMLButtonElement;
    expect(q(t.el, '.box')!.classList).not.toContain('expanded');
    expect(btn().getAttribute('aria-pressed')).toBe('false');
    btn().click();
    await flush(t.f);
    expect(q(t.el, '.box')!.classList).toContain('expanded');
    expect(btn().getAttribute('aria-pressed')).toBe('true');
    expect(btn().getAttribute('aria-label')).toBe('Collapse message box');
    key(t.el, 'Escape');
    await flush(t.f);
    expect(q(t.el, '.box')!.classList).not.toContain('expanded');
  });

  it('sending collapses an expanded box', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    (q(t.el, '.expand') as HTMLButtonElement).click();
    type(t.el, 'long prompt');
    key(t.el, 'Enter', { metaKey: true });
    await flush(t.f);
    expect(q(t.el, '.box')!.classList).not.toContain('expanded');
  });

  it('in the tall editor Enter is a new line and Cmd+Enter sends', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    (q(t.el, '.expand') as HTMLButtonElement).click();
    await flush(t.f);
    expect(q(t.el, '.f-hint')!.textContent).toBe('⌘⏎ send · ⏎ new line');
    type(t.el, 'line one');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
    key(t.el, 'Enter', { metaKey: true });
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', 'line one', []);
  });

  it('file changes show inline as a numbered diff, open by default', async () => {
    const write: ChatBlock = { kind: 'tool_use', id: 'w', name: 'Write', arg: '/p/a.txt', ts_ms: null, diff: { path: '/p/a.txt', old_text: null, new_text: 'one\ntwo' } };
    const edit: ChatBlock = { kind: 'tool_use', id: 'e', name: 'Edit', arg: '/p/a.txt', ts_ms: null, diff: { path: '/p/a.txt', old_text: 'one\ntwo', new_text: 'one\nTWO' } };
    const ok = (id: string): ChatBlock => ({ kind: 'tool_result', tool_use_id: id, is_error: false, summary: 'ok', text: 'ok', ts_ms: null });
    const t = setup({ type: 'ready' }, [prompt('go'), write, ok('w'), text('done'), edit, ok('e')]);
    await flush(t.f);
    const diffs = qa(t.el, '.diff');
    expect(diffs.length).toBe(2);
    const rows = (d: HTMLElement) => qa(d, '.d-row').map((r) => `${r.dataset['kind']}:${q(r, '.d-no')!.textContent!.trim()}:${q(r, '.d-text')!.textContent}`);
    expect(rows(diffs[0])).toEqual(['add:1:one', 'add:2:two']);
    expect(rows(diffs[1])).toEqual(['ctx:1:one', 'del:2:two', 'add:2:TWO']);
    const results = qa(t.el, '.call-result').map((r) => r.textContent!.trim());
    expect(results).toContain('⎿ Added 2 lines');
    expect(results).toContain('⎿ Added 1 line, removed 1');
  });

  describe('/ menu', () => {
    const ids = (el: HTMLElement) => qa(el, '[role=option]').map((r) => r.getAttribute('data-id'));

    it('typing / opens menu with hmux and adapter commands', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      expect(q(t.el, '[role=listbox]')).toBeNull();
      type(t.el, '/');
      await flush(t.f);
      expect(ids(t.el)).toEqual(['action:login', 'action:logout', 'cmd:compact']);
      expect(input(t.el).el.getAttribute('aria-expanded')).toBe('true');
      expect(input(t.el).el.getAttribute('aria-activedescendant')).toBe('hmx-cmd-action:login');
      expect(t.api.authStatus).toHaveBeenCalled();
    });

    it('shows only hmux commands before adapter commands arrive', async () => {
      const t = setup({ type: 'ready' }, [], { acpCommands: vi.fn().mockResolvedValue([]) });
      await flush(t.f);
      type(t.el, '/');
      await flush(t.f);
      expect(ids(t.el)).toEqual(['action:login', 'action:logout']);
      t.pushCommands('a1', [{ name: 'compact', description: 'c', hint: null }]);
      await flush(t.f);
      expect(ids(t.el)).toContain('cmd:compact');
    });

    it('enter on /login runs authLogin and clears draft', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(t.api.authLogin).toHaveBeenCalled();
      expect(t.api.acpPrompt).not.toHaveBeenCalled();
      expect(input(t.el).value).toBe('');
      expect(t.f.componentInstance.logins).toBe(0);
    });

    it('needs_terminal emits login', async () => {
      const t = setup({ type: 'ready' }, [], { authLogin: vi.fn().mockResolvedValue({ type: 'needs_terminal' }) });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(t.f.componentInstance.logins).toBe(1);
    });

    it('shows a notice while login is pending and on failure', async () => {
      let rej: (e: unknown) => void = () => {};
      const t = setup({ type: 'ready' }, [], { authLogin: vi.fn().mockReturnValue(new Promise((_, r) => (rej = r))) });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain('Finish logging in in your browser…');
      rej('boom');
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain("Couldn't log in: boom");
    });

    it('picking adapter command fills /name and space', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      type(t.el, '/comp');
      await flush(t.f);
      expect(ids(t.el)).toEqual(['cmd:compact']);
      key(t.el, 'Tab');
      await flush(t.f);
      expect(input(t.el).value).toBe('/compact ');
      expect(t.api.acpPrompt).not.toHaveBeenCalled();
      expect(q(t.el, '[role=listbox]')).toBeNull();
    });

    it('esc closes menu without cancelling', async () => {
      const t = setup({ type: 'running' });
      await flush(t.f);
      type(t.el, '/');
      await flush(t.f);
      key(t.el, 'Escape');
      await flush(t.f);
      expect(q(t.el, '[role=listbox]')).toBeNull();
      expect(t.api.acpCancel).not.toHaveBeenCalled();
      expect(input(t.el).value).toBe('/');
    });

    it('menu closes once a space follows the command', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      type(t.el, '/compact');
      await flush(t.f);
      expect(q(t.el, '[role=listbox]')).not.toBeNull();
      type(t.el, '/compact ');
      await flush(t.f);
      expect(q(t.el, '[role=listbox]')).toBeNull();
    });

    it('acp-commands event for another agent is ignored', async () => {
      const t = setup({ type: 'ready' }, [], { acpCommands: vi.fn().mockResolvedValue([]) });
      await flush(t.f);
      t.pushCommands('other', [{ name: 'zzz', description: 'z', hint: null }]);
      type(t.el, '/');
      await flush(t.f);
      expect(ids(t.el)).not.toContain('cmd:zzz');
    });
    it('a pending login does not hide the crashed notice and its Restart', async () => {
      const t = setup({ type: 'crashed', stderr_tail: '' }, [], { authLogin: vi.fn().mockReturnValue(new Promise(() => {})) });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain('Claude stopped.');
      expect(q(t.el, '.restart')).not.toBeNull();
    });

    it('a failure note clears on the next state change and on input', async () => {
      const t = setup({ type: 'ready' }, [], { authLogout: vi.fn().mockRejectedValue('nope') });
      await flush(t.f);
      type(t.el, '/logout');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain("Couldn't log out: nope");
      t.pushState({ type: 'running' });
      await flush(t.f);
      expect(q(t.el, '.notice')).toBeNull();
      t.pushState({ type: 'ready' });
      type(t.el, '/logout');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(q(t.el, '.notice')).not.toBeNull();
      type(t.el, 'hi');
      await flush(t.f);
      expect(q(t.el, '.notice')).toBeNull();
    });
  });

  describe('/ account actions', () => {
    const row = (el: HTMLElement, id: string) => q(el, `[role=option][data-id="${id}"]`) as HTMLButtonElement;

    it('has no ⋯ of its own (the pane status line has it)', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      expect(q(t.el, 'button[aria-label="More actions"]')).toBeNull();
    });

    it('a second /login while the first is pending does not call authLogin again', async () => {
      const t = setup({ type: 'ready' }, [], { authLogin: vi.fn().mockReturnValue(new Promise(() => {})) });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      expect(row(t.el, 'action:login').disabled).toBe(true);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(t.api.authLogin).toHaveBeenCalledTimes(1);
    });

    it('a state event during an in-flight action keeps the pending note', async () => {
      const t = setup({ type: 'ready' }, [], { authLogin: vi.fn().mockReturnValue(new Promise(() => {})) });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      t.pushState({ type: 'running' });
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain('Finish logging in in your browser…');
    });

    it('the not-logged-in Log in button is disabled while a login is in flight', async () => {
      const t = setup({ type: 'not_logged_in' }, [], { authLogin: vi.fn().mockReturnValue(new Promise(() => {})) });
      await flush(t.f);
      expect((q(t.el, '.notice button') as HTMLButtonElement).disabled).toBe(false);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect((q(t.el, '.notice button') as HTMLButtonElement).disabled).toBe(true);
    });

    it('/reload of a tab at work waits for it', async () => {
      const t = setup({ type: 'running' }, [], { acpRestartWhenDone: vi.fn().mockResolvedValue(true) });
      await flush(t.f);
      await (t.f.componentInstance.pane() as unknown as { runAction(id: string): Promise<void> }).runAction('reload');
      expect(t.api.acpReload).not.toHaveBeenCalled();
    });

    it('a waiting restart is one line above the message box, with Restart now and Cancel', async () => {
      const acpCancelRestart = vi.fn().mockResolvedValue(undefined);
      const t = setup({ type: 'running' }, [], { acpRestartWaits: vi.fn().mockResolvedValue(true), acpCancelRestart });
      await flush(t.f);
      const line = q(t.el, '.composer hmx-restart-line')!;
      expect(line.nextElementSibling!.querySelector('.hmx-msgbox')).not.toBeNull();
      expect(line.querySelector('[role=status]')!.textContent).toBe('Restarts when Claude finishes');
      const [now, cancel] = qa(line, 'button');
      expect([now.textContent, cancel.textContent]).toEqual(['Restart now', 'Cancel']);
      cancel.click();
      expect(acpCancelRestart).toHaveBeenCalledWith('a1');
      expect(t.api.acpReload).not.toHaveBeenCalled();
      now.click();
      expect(t.api.acpReload).toHaveBeenCalledWith('a1');
    });

    it('no line without a waiting restart', async () => {
      const t = setup({ type: 'running' }, [], { acpRestartWaits: vi.fn().mockResolvedValue(false) });
      await flush(t.f);
      expect(q(t.el, 'hmx-restart-line')).toBeNull();
    });

    it('reload during a pending login does nothing and keeps the note', async () => {
      const t = setup({ type: 'ready' }, [], { authLogin: vi.fn().mockReturnValue(new Promise(() => {})) });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      void (t.f.componentInstance.pane() as unknown as { runAction(id: string): Promise<void> }).runAction('reload');
      await flush(t.f);
      expect(t.api.acpReload).not.toHaveBeenCalled();
      expect(q(t.el, '.notice')!.textContent).toContain('Finish logging in in your browser…');
    });

    it('Enter on a disabled /login row does not send it as a prompt', async () => {
      const t = setup({ type: 'ready' }, [], { authLogin: vi.fn().mockReturnValue(new Promise(() => {})) });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      type(t.el, '/Login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      type(t.el, '/logout');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(t.api.acpPrompt).not.toHaveBeenCalled();
    });

    it('typing a path does not open an empty menu', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      type(t.el, '/Users/sam');
      await flush(t.f);
      expect(q(t.el, '[role=listbox]')).toBeNull();
      expect(input(t.el).el.getAttribute('aria-expanded')).toBe('false');
    });

    it('the not-logged-in notice reads as pending while a login runs', async () => {
      const t = setup({ type: 'not_logged_in' }, [], { authLogin: vi.fn().mockReturnValue(new Promise(() => {})) });
      await flush(t.f);
      type(t.el, '/login');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain('Finish logging in in your browser…');
    });
  });

  describe('model and effort pickers', () => {
    const CFG: AcpConfigOption[] = [
      { id: 'model', name: 'Model', category: 'model', current: 'opus', options: [{ value: 'default', name: 'Default' }, { value: 'opus', name: 'Opus' }] },
      { id: 'effort', name: 'Effort', category: 'thought_level', current: 'medium', options: [{ value: 'low', name: 'Low' }, { value: 'medium', name: 'Medium' }] },
    ];
    const names = (el: HTMLElement) => Array.from(el.querySelectorAll('hmx-option-picker .hmx-pill')).map((p) => p.textContent!.trim());

    it('loads the config on init and follows acp-config events for this agent only', async () => {
      const t = setup({ type: 'ready' }, [], { acpConfig: vi.fn().mockResolvedValue(CFG) });
      await flush(t.f);
      expect(t.api.acpConfig).toHaveBeenCalledWith('a1');
      expect(names(t.el)).toEqual(['Opus', 'Medium']);
      t.pushConfig('other', [{ ...CFG[0], current: 'default' }]);
      await flush(t.f);
      expect(names(t.el)).toEqual(['Opus', 'Medium']);
      t.pushConfig('a1', [{ ...CFG[0], current: 'default' }, CFG[1]]);
      await flush(t.f);
      expect(names(t.el)).toEqual(['Default', 'Medium']);
    });

    it('sit directly under the message box, above the status line', async () => {
      const t = setup({ type: 'ready' });
      await flush(t.f);
      const footer = q(t.el, 'hmx-chat-footer')!;
      const foot = q(t.el, '.foot')!;
      expect(footer.compareDocumentPosition(foot) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it('stay enabled while a turn runs (the pick is held until it ends)', async () => {
      const t = setup({ type: 'running' }, [], { acpConfig: vi.fn().mockResolvedValue(CFG) });
      await flush(t.f);
      expect(Array.from(t.el.querySelectorAll<HTMLButtonElement>('hmx-option-picker .hmx-pill')).every((b) => !b.disabled)).toBe(true);
    });

    it('are disabled while the tab starts', async () => {
      const t = setup({ type: 'starting' }, [], { acpConfig: vi.fn().mockResolvedValue(CFG) });
      await flush(t.f);
      expect(Array.from(t.el.querySelectorAll<HTMLButtonElement>('hmx-option-picker .hmx-pill')).every((b) => b.disabled)).toBe(true);
    });

    it('a failed pick shows the error in the action notice', async () => {
      const t = setup({ type: 'ready' }, [], { acpConfig: vi.fn().mockResolvedValue(CFG), acpSetConfig: vi.fn().mockRejectedValue('nope') });
      await flush(t.f);
      q(t.el, 'hmx-option-picker .hmx-pill')!.click();
      await flush(t.f);
      q(t.el, '[data-value="default"]')!.click();
      await flush(t.f);
      expect(q(t.el, '.notice')!.textContent).toContain("Couldn't change Model: nope");
    });
  });
});

describe('context handoff', () => {
  const BRIEF = 'Goal: x';
  async function ctxSetup(pct = 80, over: Record<string, unknown> = {}) {
    const t = setup({ type: 'ready' }, [text('hello')], { acpLastReply: vi.fn().mockResolvedValue(BRIEF), acpRollover: vi.fn().mockResolvedValue(undefined), ...over });
    t.f.componentInstance.agent.set({ ...agent(), contextPct: pct });
    t.f.detectChanges();
    await flush(t.f);
    return t;
  }
  const pickItem = async (t: Awaited<ReturnType<typeof ctxSetup>>, i: number) => {
    q(t.el, '.ctx')!.click();
    t.f.detectChanges();
    qa(t.el, '[role=menuitem]')[i].click();
    await flush(t.f);
  };
  const writeBrief = async (t: Awaited<ReturnType<typeof ctxSetup>>) => {
    await pickItem(t, 1);
    t.pushState({ type: 'running' });
    await flush(t.f);
    t.pushState({ type: 'ready' });
    await flush(t.f);
  };
  const panel = (t: Awaited<ReturnType<typeof ctxSetup>>) => q(t.el, '.handoff');

  it('compact_event_sends_slash_compact', async () => {
    const t = await ctxSetup();
    await pickItem(t, 0);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', '/compact');
  });

  it('handoff_holds_auto_compact_before_sending_the_brief_prompt', async () => {
    const t = await ctxSetup();
    await pickItem(t, 1);
    expect(t.api.acpHoldAutoCompact).toHaveBeenCalledWith('a1');
    expect(t.api.acpHoldAutoCompact.mock.invocationCallOrder[0]).toBeLessThan(t.api.acpPrompt.mock.invocationCallOrder[0]);
  });

  it('handoff_event_sends_the_brief_prompt', async () => {
    const t = await ctxSetup();
    await pickItem(t, 1);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', BRIEF_PROMPT);
    expect(panel(t)).toBeNull();
  });

  it('a_mac_lost_while_the_brief_is_written_ends_the_handoff', async () => {
    const t = await ctxSetup();
    await pickItem(t, 1);
    t.pushState({ type: 'running' });
    t.pushState({ type: 'waiting_for_app', name: 'Studio' });
    t.pushState({ type: 'running' });
    t.pushState({ type: 'ready' });
    await flush(t.f);
    expect(t.api.acpLastReply).not.toHaveBeenCalled();
    expect(panel(t)).toBeNull();
  });

  it('brief_reply_opens_review_panel_with_the_reply_text', async () => {
    const t = await ctxSetup();
    await writeBrief(t);
    expect(panel(t)).not.toBeNull();
    expect((q(t.el, '.handoff textarea') as HTMLTextAreaElement).value).toBe(BRIEF);
  });

  it('blank_reply_returns_to_idle_with_note', async () => {
    const t = await ctxSetup(80, { acpLastReply: vi.fn().mockResolvedValue('  ') });
    await writeBrief(t);
    expect(panel(t)).toBeNull();
    expect(t.el.textContent).toContain("Couldn't get a brief");
  });

  it('crashed_turn_returns_to_idle_without_panel', async () => {
    const t = await ctxSetup();
    await pickItem(t, 1);
    t.pushState({ type: 'running' });
    await flush(t.f);
    t.pushState({ type: 'crashed', stderr_tail: '' });
    await flush(t.f);
    expect(panel(t)).toBeNull();
    expect(t.api.acpLastReply).not.toHaveBeenCalled();
  });

  it('stopping_the_brief_turn_returns_to_idle_without_panel', async () => {
    const t = await ctxSetup();
    await pickItem(t, 1);
    t.pushState({ type: 'running' });
    await flush(t.f);
    q(t.el, '.stop')!.click();
    t.pushState({ type: 'ready' });
    await flush(t.f);
    expect(panel(t)).toBeNull();
    expect(t.api.acpLastReply).not.toHaveBeenCalled();
  });

  it('start_new_session_calls_rollover_with_the_trimmed_edited_brief', async () => {
    const t = await ctxSetup();
    await writeBrief(t);
    const ta = q(t.el, '.handoff textarea') as HTMLTextAreaElement;
    ta.value = '  edited brief \n';
    ta.dispatchEvent(new Event('input'));
    await flush(t.f);
    q(t.el, '.handoff .h-start')!.click();
    await flush(t.f);
    expect(t.api.acpRollover).toHaveBeenCalledWith('a1', 'edited brief');
    expect(panel(t)).toBeNull();
  });

  it('blank_brief_disables_start', async () => {
    const t = await ctxSetup();
    await writeBrief(t);
    const ta = q(t.el, '.handoff textarea') as HTMLTextAreaElement;
    ta.value = '   ';
    ta.dispatchEvent(new Event('input'));
    await flush(t.f);
    expect((q(t.el, '.handoff .h-start') as HTMLButtonElement).disabled).toBe(true);
  });

  it('cancel_keeps_the_session_and_calls_nothing', async () => {
    const t = await ctxSetup();
    await writeBrief(t);
    q(t.el, '.handoff .h-cancel')!.click();
    await flush(t.f);
    expect(panel(t)).toBeNull();
    expect(t.api.acpRollover).not.toHaveBeenCalled();
  });

  it('rollover_error_shows_a_note_and_keeps_the_panel', async () => {
    const t = await ctxSetup(80, { acpRollover: vi.fn().mockRejectedValue(new Error('Claude is busy')) });
    await writeBrief(t);
    q(t.el, '.handoff .h-start')!.click();
    await flush(t.f);
    expect(panel(t)).not.toBeNull();
    expect(t.el.textContent).toContain('Claude is busy');
  });

  it('a_ready_before_the_brief_turn_runs_does_not_open_the_panel', async () => {
    const t = await ctxSetup();
    await pickItem(t, 1);
    t.pushState({ type: 'starting' });
    t.pushState({ type: 'ready' });
    await flush(t.f);
    expect(panel(t)).toBeNull();
    expect(t.api.acpLastReply).not.toHaveBeenCalled();
    t.pushState({ type: 'running' });
    t.pushState({ type: 'ready' });
    await flush(t.f);
    expect(panel(t)).not.toBeNull();
  });

  it('handoff_is_refused_with_queued_messages', async () => {
    const t = await ctxSetup();
    t.pushQueue([{ id: 1, text: 'later', files: [] }]);
    await flush(t.f);
    await pickItem(t, 1);
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
    expect(t.el.textContent).toContain('queued messages');
  });

  it('a_queued_message_running_after_the_brief_aborts_with_a_note', async () => {
    const t = await ctxSetup();
    await pickItem(t, 1);
    t.pushState({ type: 'running' });
    t.pushQueue([{ id: 1, text: 'later', files: [] }]);
    await flush(t.f);
    t.pushState({ type: 'ready' });
    await flush(t.f);
    expect(panel(t)).toBeNull();
    expect(t.api.acpLastReply).not.toHaveBeenCalled();
    expect(t.el.textContent).toContain('Queued messages ran first');
  });

  it('a_failed_start_does_not_leave_the_handoff_waiting', async () => {
    const t = await ctxSetup();
    await pickItem(t, 1);
    t.pushState({ type: 'crashed', stderr_tail: '' });
    await flush(t.f);
    t.pushState({ type: 'running' });
    t.pushState({ type: 'ready' });
    await flush(t.f);
    expect(panel(t)).toBeNull();
  });
});

describe('Enter on an empty box with queued messages', () => {
  const Q = [{ id: 7, text: 'one', files: [] as string[] }, { id: 8, text: 'two', files: [] as string[] }];

  it('sends the queue now, oldest first: send-now on the first, the rest follow in order', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    t.pushQueue(Q);
    await flush(t.f);
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpSendNow).toHaveBeenCalledTimes(1);
    expect(t.api.acpSendNow).toHaveBeenCalledWith('a1', 7);
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
  });

  it('while a turn is running plain Enter does nothing: the queue goes out when the turn ends', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue(Q);
    await flush(t.f);
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpSendNow).not.toHaveBeenCalled();
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
  });

  it.each([['metaKey'], ['ctrlKey']])('while a turn is running %s+Enter stops it and sends the queue now', async (mod) => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue(Q);
    await flush(t.f);
    key(t.el, 'Enter', { [mod]: true });
    await flush(t.f);
    expect(t.api.acpSendNow).toHaveBeenCalledTimes(1);
    expect(t.api.acpSendNow).toHaveBeenCalledWith('a1', 7);
  });

  it('with text typed, Enter still queues that text and does not send the queue', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushQueue(Q);
    await flush(t.f);
    type(t.el, 'three');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', 'three', []);
    expect(t.api.acpSendNow).not.toHaveBeenCalled();
  });

  it('with no queue an empty Enter sends nothing', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpSendNow).not.toHaveBeenCalled();
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
  });

  it('the hint says what Enter does: idle sends the queue, mid-turn ⌘⏎ sends it now', async () => {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    t.pushQueue(Q);
    await flush(t.f);
    expect(t.el.querySelector('.f-hint')!.textContent).toContain('⏎ send queued');
    t.pushState({ type: 'running' });
    await flush(t.f);
    expect(t.el.querySelector('.f-hint')!.textContent).toContain('⌘⏎ send queued now');
  });
});

describe('ChatPaneComponent board confirms', () => {
  const c = (id: number, agentId = 'a1', ticketId = id): BoardConfirmDto => ({
    id, agentId, workspaceId: 'w1', ticketId, ticketTitle: `Ticket ${ticketId}`, action: 'delete', expiresMs: 0,
  });

  it('renders_one_card_per_pending_confirm_oldest_first', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushConfirms([c(9), c(3), c(5, 'other')]);
    await flush(t.f);
    const cards = qa(t.el, 'hmx-board-confirm-card');
    expect(cards.length).toBe(2);
    expect(cards[0].textContent).toContain('T-3');
    expect(cards[1].textContent).toContain('T-9');
  });

  it('shows_confirms_already_pending_when_it_opens', async () => {
    const t = setup({ type: 'running' }, [], { boardConfirms: vi.fn().mockResolvedValue([c(2)]) });
    await flush(t.f);
    expect(qa(t.el, 'hmx-board-confirm-card').length).toBe(1);
  });

  it('allow_calls_respond_and_card_goes_on_event', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushConfirms([c(7)]);
    await flush(t.f);
    qa(q(t.el, 'hmx-board-confirm-card')!, 'button').find((b) => b.textContent!.trim() === 'Allow')!.click();
    expect(t.api.boardConfirmRespond).toHaveBeenCalledWith(7, true);
    t.pushConfirms([]);
    await flush(t.f);
    expect(q(t.el, 'hmx-board-confirm-card')).toBeNull();
  });

  it('respond_error_shows_inline_and_keeps_card', async () => {
    const t = setup({ type: 'running' }, [], { boardConfirmRespond: vi.fn().mockRejectedValue('That request is no longer open.') });
    await flush(t.f);
    t.pushConfirms([c(7)]);
    await flush(t.f);
    qa(q(t.el, 'hmx-board-confirm-card')!, 'button').find((b) => b.textContent!.trim() === 'Deny')!.click();
    await flush(t.f);
    expect(t.api.boardConfirmRespond).toHaveBeenCalledWith(7, false);
    expect(q(t.el, 'hmx-board-confirm-card [role=alert]')!.textContent).toContain('That request is no longer open.');
  });
});

describe('ChatPaneComponent suggested rules', () => {
  const rule = (id: number, agentId = 'a1'): RuleSuggestionDto => ({ id, agentId, text: `Rule ${id}` });

  it('chat_shows_only_this_tabs_rules_after_board_confirms', async () => {
    const t = setup({ type: 'running' });
    await flush(t.f);
    t.pushRules([rule(2), rule(3, 'other')]);
    t.pushConfirms([{ id: 7, agentId: 'a1', workspaceId: 'w1', ticketId: 4, ticketTitle: 'T', action: 'delete', expiresMs: 0 }]);
    await flush(t.f);
    const cards = qa(t.el, 'hmx-board-confirm-card, hmx-rule-suggestions');
    expect(cards.map((c) => c.tagName.toLowerCase())).toEqual(['hmx-board-confirm-card', 'hmx-rule-suggestions']);
    expect(cards[1].textContent).toContain('1 suggested rule');
    qa(cards[1], 'button').find((b) => b.textContent!.trim() === 'Dismiss')!.click();
    expect(t.api.aboutYouAnswer).toHaveBeenCalledWith(2, false, 'Rule 2');
  });
});

describe('picker shortcuts', () => {
  async function ready() {
    const t = setup({ type: 'ready' });
    await flush(t.f);
    const footer = t.f.debugElement.query(By.directive(ChatFooterComponent)).componentInstance as ChatFooterComponent;
    const cycle = vi.spyOn(footer, 'cycle').mockImplementation(() => {});
    const open = vi.spyOn(footer, 'open').mockImplementation(() => {});
    const on = (target: HTMLElement, init: KeyboardEventInit) => {
      const e = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
      target.dispatchEvent(e);
      return e;
    };
    return { ...t, cycle, open, on };
  }

  it('⇧Tab in the composer cycles the mode', async () => {
    const t = await ready();
    const e = t.on(input(t.el).el, { key: 'Tab', shiftKey: true });
    expect(t.cycle).toHaveBeenCalledWith('mode');
    expect(e.defaultPrevented).toBe(true);
  });

  it('⇧Tab outside the composer keeps moving focus', async () => {
    const t = await ready();
    const e = t.on(q(t.el, '.body')!, { key: 'Tab', shiftKey: true });
    expect(t.cycle).not.toHaveBeenCalled();
    expect(e.defaultPrevented).toBe(false);
  });

  it('⇧Tab while the / menu is open does not cycle', async () => {
    const t = await ready();
    type(t.el, '/');
    await flush(t.f);
    t.on(input(t.el).el, { key: 'Tab', shiftKey: true });
    expect(t.cycle).not.toHaveBeenCalled();
  });

  it('⌥E cycles effort, matched by code (macOS types ´)', async () => {
    const t = await ready();
    const e = t.on(q(t.el, '.body')!, { key: '´', code: 'KeyE', altKey: true });
    expect(t.cycle).toHaveBeenCalledWith('thought_level');
    expect(e.defaultPrevented).toBe(true);
  });

  it('⌥P opens the model picker and ⌥M the mode picker', async () => {
    const t = await ready();
    t.on(input(t.el).el, { key: 'π', code: 'KeyP', altKey: true });
    t.on(input(t.el).el, { key: 'µ', code: 'KeyM', altKey: true });
    expect(t.open.mock.calls).toEqual([['model'], ['mode']]);
  });

  it('⌥ keys with ⌘ or ⌃ also held do nothing', async () => {
    const t = await ready();
    t.on(input(t.el).el, { key: 'π', code: 'KeyP', altKey: true, metaKey: true });
    t.on(input(t.el).el, { key: 'π', code: 'KeyP', altKey: true, ctrlKey: true });
    t.on(input(t.el).el, { key: '´', code: 'KeyE', altKey: true, shiftKey: true });
    expect(t.open).not.toHaveBeenCalled();
    expect(t.cycle).not.toHaveBeenCalled();
  });

  it('a palette request for this tab opens its picker; one for another tab does not', async () => {
    const t = await ready();
    const svc = TestBed.inject(PickerShortcuts);
    svc.ask('other', 'model');
    await flush(t.f);
    expect(t.open).not.toHaveBeenCalled();
    svc.ask('a1', 'model');
    await flush(t.f);
    expect(t.open).toHaveBeenCalledWith('model');
  });
});

describe('ChatPaneComponent ticket ask', () => {
  const ask = { workspaceId: 'w1', id: 4, question: 'Approve the mock?', detail: 'Background', file: 'docs/m.html', approval: true };

  it('shows_the_open_question_with_approve_and_request_changes', async () => {
    const ticketAnswer = vi.fn().mockResolvedValue(undefined);
    const t = setup({ type: 'running' }, [], { ticketOpenAsk: vi.fn().mockResolvedValue(ask), ticketAnswer, onBoardChanged: vi.fn(() => Promise.resolve(() => {})) });
    await flush(t.f);
    const card = q(t.el, 'hmx-needs-you')!;
    expect(card.textContent).toContain('Approve the mock?');
    expect(card.textContent).toContain('Details');
    qa(card, 'button').find((b) => b.textContent!.trim() === 'Approve')!.click();
    expect(ticketAnswer).toHaveBeenCalledWith('w1', 4, 'Approved. Go ahead.');
    await flush(t.f);
    expect(q(t.el, 'hmx-needs-you')).toBeNull();
  });

  it('answers_once_on_a_double_click_and_a_failure_does_not_stick_to_the_next_ask', async () => {
    let finish!: () => void;
    const ticketAnswer = vi.fn(() => new Promise<void>((_, reject) => (finish = () => reject(new Error('not allowed')))));
    let onBoard!: () => void;
    const ticketOpenAsk = vi.fn().mockResolvedValue(ask);
    const t = setup({ type: 'running' }, [], { ticketOpenAsk, ticketAnswer, onBoardChanged: vi.fn((cb: () => void) => ((onBoard = cb), Promise.resolve(() => {}))) });
    await flush(t.f);
    const approve = () => qa(q(t.el, 'hmx-needs-you')!, 'button').find((b) => b.textContent!.trim() === 'Approve')!;
    approve().click();
    t.f.detectChanges();
    expect((approve() as HTMLButtonElement).disabled).toBe(true);
    approve().click();
    expect(ticketAnswer).toHaveBeenCalledTimes(1);
    finish();
    await flush(t.f);
    expect(q(t.el, 'hmx-needs-you [role=alert]')!.textContent).toContain('not allowed');
    ticketOpenAsk.mockResolvedValue({ ...ask, question: 'Next question?' });
    onBoard();
    await flush(t.f);
    expect(q(t.el, 'hmx-needs-you')!.textContent).toContain('Next question?');
    expect(q(t.el, 'hmx-needs-you [role=alert]')).toBeNull();
  });

  describe('from a planner', () => {
    const plan = [
      { question: 'Which layout?', detail: 'You will see it.', choices: [{ name: 'A section (Recommended)', line: 'Its own place' }, { name: 'A line', line: '' }] },
      { question: 'May the full check run?', detail: '', choices: [] },
    ];
    const planAsk = { workspaceId: 'w1', id: 4, question: 'Which layout?\nMay the full check run?', detail: null, file: null, approval: false, mustAsk: 'It interrupts you', plan };
    async function planner(asked: object, over: Record<string, unknown> = {}) {
      const t = setup({ type: 'ready' }, [], { ticketOpenAsk: vi.fn().mockResolvedValue(asked), onBoardChanged: vi.fn(() => Promise.resolve(() => {})), ...over });
      await flush(t.f);
      const card = () => q(t.el, '.composer hmx-question-card');
      const press = (name: string) => {
        (qa(card()!, 'button').find((b) => b.textContent!.trim() === name) as HTMLButtonElement).click();
        t.f.detectChanges();
      };
      return { ...t, card, press };
    }

    it('is the question card, one question at a time, and the answers go to the planner', async () => {
      const t = await planner(planAsk);
      expect(q(t.el, 'hmx-needs-you')).toBeNull();
      expect(t.card()!.textContent).toContain('Question 1 of 2');
      expect(t.card()!.textContent).toContain('Which layout?');
      expect(t.card()!.textContent).toContain('It interrupts you');
      expect(qa(t.card()!, '.q-opt').map((o) => o.querySelector('.o-title')!.textContent)).toEqual(['A section (Recommended)', 'A line']);
      (qa(t.card()!, 'input[type=radio]')[1] as HTMLInputElement).click();
      t.f.detectChanges();
      t.press('Next');
      expect(t.card()!.textContent).toContain('May the full check run?');
      const own = q(t.card()!, 'input[type=text]') as HTMLInputElement;
      own.value = 'yes, tonight';
      own.dispatchEvent(new Event('input'));
      t.f.detectChanges();
      t.press('Submit');
      expect(t.api.acpPrompt).toHaveBeenCalledExactlyOnceWith('a1', 'Which layout?\nA line\n\nMay the full check run?\nyes, tonight', []);
      await flush(t.f);
      expect(t.card()).toBeNull();
    });

    it('Open mock asks the page and leaves the question open', async () => {
      const t = await planner(planAsk);
      const open = () => qa(t.card()!, 'button').find((b) => b.textContent!.trim() === 'Open mock') ?? null;
      expect(open()).toBeNull();
      t.f.componentInstance.mock.set(true);
      t.f.detectChanges();
      (qa(t.card()!, 'input[type=radio]')[1] as HTMLInputElement).click();
      t.f.detectChanges();
      t.press('Open mock');
      await flush(t.f);
      expect(t.f.componentInstance.opened).toBe(1);
      expect(t.api.acpPrompt).not.toHaveBeenCalled();
      expect(t.card()).not.toBeNull();
      expect((qa(t.card()!, 'input[type=radio]')[1] as HTMLInputElement).checked).toBe(true);
    });

    it('one question needs no numbering, and its answer goes alone', async () => {
      const t = await planner({ ...planAsk, question: 'Which layout?', plan: plan.slice(0, 1) });
      expect(q(t.card()!, '.q-msg')!.textContent).toBe('Which layout?');
      (qa(t.card()!, 'input[type=radio]')[0] as HTMLInputElement).click();
      const own = q(t.card()!, 'input[type=text]') as HTMLInputElement;
      own.value = 'but smaller';
      own.dispatchEvent(new Event('input'));
      t.f.detectChanges();
      t.press('Submit');
      expect(t.api.acpPrompt).toHaveBeenCalledExactlyOnceWith('a1', 'A section\nbut smaller', []);
    });

    it('Submit waits for an answer; Skip leaves it to the planner', async () => {
      const t = await planner(planAsk);
      t.press('Next');
      const submit = qa(t.card()!, 'button').find((b) => b.textContent!.trim() === 'Submit') as HTMLButtonElement;
      expect(submit.disabled).toBe(true);
      t.press('Skip');
      expect(t.api.acpPrompt).toHaveBeenCalledExactlyOnceWith('a1', 'Go with your own pick.', []);
    });

    it('an answer that does not go through keeps the card and says so', async () => {
      const t = await planner(planAsk, { acpPrompt: vi.fn().mockRejectedValue(new Error('gone')) });
      t.press('Skip');
      await flush(t.f);
      expect(q(t.card()!, '[role=alert]')!.textContent).toContain('gone');
    });
  });

  it('shows_nothing_without_an_open_question', async () => {
    const t = setup({ type: 'running' }, [], { ticketOpenAsk: vi.fn().mockResolvedValue(null), onBoardChanged: vi.fn(() => Promise.resolve(() => {})) });
    await flush(t.f);
    expect(q(t.el, 'hmx-needs-you')).toBeNull();
  });
});

describe('ChatPaneComponent dictation', () => {
  const key = (type: 'keydown' | 'keyup', o: KeyboardEventInit = {}) =>
    new KeyboardEvent(type, { code: 'Space', key: ' ', altKey: true, bubbles: true, cancelable: true, ...o });

  async function rig(draft = '') {
    const v = await fakeVoice();
    const s = setup({ type: 'ready' }, [], {}, v.voice);
    await flush(s.f);
    if (draft) type(s.el, draft);
    await flush(s.f);
    return { ...s, ...v };
  }

  it('⌥Space in the box starts dictation for this tab and swallows the key', async () => {
    const { el, voice } = await rig();
    const down = key('keydown');
    input(el).el.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(true);
    expect(voice.ownerId()).toBe('a1');
  });

  it('a held key repeating does not restart, release stops', async () => {
    const { el, api } = await rig();
    input(el).el.dispatchEvent(key('keydown'));
    input(el).el.dispatchEvent(key('keydown', { repeat: true }));
    await Promise.resolve();
    input(el).el.dispatchEvent(key('keyup', { altKey: false }));
    expect(api.calls).toEqual(['start', 'stop']);
  });

  it('streams text into the draft after what was typed', async () => {
    const { el, f, api } = await rig('fix');
    input(el).select(3);
    input(el).el.dispatchEvent(key('keydown'));
    await Promise.resolve();
    api.emit({ t: 'text', settled: 'the', volatile: 'bu' });
    await flush(f);
    expect(input(el).value).toBe('fix the bu');
    api.emit({ t: 'text', settled: 'the bug', volatile: '' });
    await flush(f);
    expect(input(el).value).toBe('fix the bug');
  });

  it('keeps the text after release and never sends it', async () => {
    const r = await rig();
    const { el, f, api } = r;
    input(el).el.dispatchEvent(key('keydown'));
    await Promise.resolve();
    api.emit({ t: 'text', settled: 'hello there', volatile: '' });
    input(el).el.dispatchEvent(key('keyup'));
    api.emit({ t: 'ended' });
    await flush(f);
    expect(input(el).value).toBe('hello there');
    expect(sent(r).acpPrompt).not.toHaveBeenCalled();
  });

  it('sending while dictating keeps the mic on and starts the next message with only new words', async () => {
    const r = await rig();
    const { el, f, api, voice } = r;
    input(el).el.dispatchEvent(key('keydown'));
    await Promise.resolve();
    api.emit({ t: 'text', settled: 'fix the', volatile: 'bu' });
    await flush(f);
    q(el, 'button.send')!.click();
    await flush(f);
    expect(sent(r).acpPrompt.mock.calls[0]).toContain('fix the bu');
    expect(voice.phase()).toBe('recording');
    expect(input(el).value).toBe('');
    // The engine firms up a word that has already gone.
    api.emit({ t: 'text', settled: 'fix the bug.', volatile: '' });
    await flush(f);
    expect(input(el).value).toBe('');
    api.emit({ t: 'text', settled: 'fix the bug.', volatile: 'Then test' });
    await flush(f);
    expect(input(el).value).toBe('Then test');
    q(el, 'button.send')!.click();
    await flush(f);
    expect(sent(r).acpPrompt.mock.calls[1]).toContain('Then test');
    api.emit({ t: 'text', settled: 'fix the bug. Then test it', volatile: '' });
    api.emit({ t: 'ended' });
    await flush(f);
    expect(input(el).value).toBe('it');
  });

  it('Esc while dictating cancels and restores the draft', async () => {
    const { el, f, api } = await rig('keep');
    input(el).select(4);
    input(el).el.dispatchEvent(key('keydown'));
    await Promise.resolve();
    api.emit({ t: 'text', settled: 'oops', volatile: '' });
    await flush(f);
    const esc = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    input(el).el.dispatchEvent(esc);
    await flush(f);
    expect(api.calls).toContain('cancel');
    expect(input(el).value).toBe('keep');
  });

  it('typing during dictation stops session', async () => {
    const { el, f, api, voice } = await rig();
    input(el).el.dispatchEvent(key('keydown'));
    await Promise.resolve();
    api.emit({ t: 'text', settled: 'hello', volatile: '' });
    await flush(f);
    type(el, 'hello!');
    expect(api.calls).toContain('stop');
    expect(voice.phase()).toBe('stopping');
  });

  it('closing the panel stops the dictation begun in it', async () => {
    const { el, f, api } = await rig();
    f.componentInstance.peek.set(true);
    f.componentInstance.active.set(false);
    await flush(f);
    input(el).el.dispatchEvent(key('keydown'));
    await flush(f);
    expect(api.calls).toEqual(['start']);
    f.destroy();
    expect(api.calls).toEqual(['start', 'stop']);
  });

  it('switching away from the tab stops dictation and keeps the text', async () => {
    const { el, f, api, voice } = await rig();
    input(el).el.dispatchEvent(key('keydown'));
    await Promise.resolve();
    api.emit({ t: 'text', settled: 'half done', volatile: '' });
    await flush(f);
    f.componentInstance.active.set(false);
    await flush(f);
    expect(api.calls).toContain('stop');
    expect(voice.phase()).toBe('stopping');
    expect(input(el).value).toBe('half done');
  });

  it('shows the mic pill in the footer', async () => {
    const { el } = await rig();
    expect(el.querySelector('hmx-voice-pill button.hmx-pill')).not.toBeNull();
  });
});

/** The pane's HmuxApi fake (rig's `api` is the voice engine's). */
function sent(r: { f: ComponentFixture<unknown> }) {
  return r.f.debugElement.injector.get(HmuxApi) as unknown as { acpPrompt: ReturnType<typeof vi.fn> };
}

describe('ChatPaneComponent subagent names', () => {
  const dto = (id: string, name: string, over: Partial<AcpSubagentDto> = {}): AcpSubagentDto => ({
    id, name, state: { type: 'running' }, running: true, needsYou: false, ownerTouched: false, teammate: false, ended: false, tidied: false, worktreeBranch: null,
    agent: { id, name, status: 'running', kind: 'acp', parentId: 'a1' }, ...over,
  });
  const done = { running: false, state: { type: 'ready' } as AcpTabState };
  const labels = (el: HTMLElement) => qa(el, '.foot .sn').map((b) => b.getAttribute('aria-label'));
  async function open(state: AcpTabState = { type: 'running' }, subs = [dto('s1', 'tests'), dto('s2', 'docs')], blocks: ChatBlock[] = [text('hi')]) {
    const t = setup(state, blocks);
    const names = TestBed.inject(SubagentNames);
    names.update('a1', subs);
    await flush(t.f);
    return { ...t, names };
  }

  it('shows subagent names after the status text', async () => {
    const { el } = await open();
    expect(labels(el)).toEqual(['tests, working', 'docs, working']);
    expect(q(el, '.foot')!.children[0].classList.contains('f-status')).toBe(true);
    expect(q(el, '.foot')!.children[1].tagName).toBe('HMX-SUBAGENT-NAMES');
  });

  it('keeps the names while a subagent works and the lead is idle', async () => {
    const { el } = await open({ type: 'ready' });
    expect(labels(el)).toEqual(['tests, working', 'docs, working']);
  });

  const mates = () => [dto('m1', 'Frontend', { teammate: true }), dto('s1', 'tests')];

  it('the party stands after the status and before the subagent names', async () => {
    const { el } = await open({ type: 'running' }, mates());
    expect([...q(el, '.foot')!.children].map((c) => c.tagName)).toEqual(['SPAN', 'HMX-PARTY', 'HMX-SUBAGENT-NAMES', 'SPAN']);
  });

  it('the party shows on an idle lead, and a click asks to open the teammate', async () => {
    const { el, names } = await open({ type: 'ready' }, [dto('m1', 'Frontend', { teammate: true, ...done })]);
    (q(el, 'hmx-party button') as HTMLButtonElement).click();
    expect(names.mateToOpen()).toBe('m1');
  });

  it('a teammate’s own chat has no party, and its header starts with its character', async () => {
    const t = setup({ type: 'ready' });
    t.f.componentInstance.agent.set({ id: 's1', name: 'ui', status: 'idle', kind: 'acp', parentId: 'a1', teammate: true });
    TestBed.inject(SubagentNames).update('s1', mates());
    await flush(t.f);
    expect(q(t.el, 'hmx-party')).toBeNull();
    expect(q(t.el, '.sub-head')!.firstElementChild!.getAttribute('data-job')).toBe('frontend');
  });

  it('with no subagents the bottom line is unchanged', async () => {
    const { el } = await open({ type: 'running' }, []);
    expect(q(el, 'hmx-subagent-names')).toBeNull();
  });

  it('sending the lead a message drops finished names, queued or not', async () => {
    for (const type_ of ['running', 'ready'] as const) {
      TestBed.resetTestingModule();
      const { f, el, names } = await open({ type: type_ });
      names.update('a1', [dto('s1', 'tests'), dto('s2', 'docs', done)]);
      await flush(f);
      expect(labels(el)).toEqual(['tests, working', 'docs, finished']);
      type(el, 'go on');
      key(el, 'Enter');
      await flush(f);
      expect(labels(el)).toEqual(['tests, working']);
    }
  });

  it('Stop on a name cancels that subagent only, and its name goes once it stopped', async () => {
    const { f, el, api, names } = await open();
    qa(el, '.foot .sn')[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await flush(f);
    q(el, '.foot [role=menu] button')!.click();
    await flush(f);
    expect(api.acpCancel.mock.calls).toEqual([['s1']]);
    names.update('a1', [dto('s1', 'tests', done), dto('s2', 'docs')]);
    await flush(f);
    expect(labels(el)).toEqual(['docs, working']);
  });

  it("a subagent's permission shows above the message box and answers the subagent", async () => {
    const { el, api } = await open({ type: 'running' }, [
      dto('s1', 'tests', { running: false, needsYou: true, state: { type: 'permission', request_id: 'r1', title: 'Run ls', options: [{ id: 'ok', label: 'Allow', kind: 'allow_once' }] } }),
    ]);
    q(el, '.composer hmx-subagent-cards .p-actions button')!.click();
    expect(api.acpPermission.mock.calls).toEqual([['s1', 'r1', 'ok']]);
  });

  describe('seeing the work', () => {
    const peek = (el: HTMLElement) => q(el, 'hmx-subagent-peek .who')?.textContent?.trim() ?? null;
    const name = (el: HTMLElement, i = 0) => qa(el, '.foot .sn')[i];
    const status = (el: HTMLElement) => q(el, '.f-status')!;

    it('a request from the sidebar keeps it on screen, also when asked before its name was there', async () => {
      const { f, el, api, names } = await open({ type: 'running' }, []);
      names.requestPin('a1', 's2');
      await flush(f);
      expect(peek(el)).toBeNull();
      names.update('a1', [dto('s1', 'tests'), dto('s2', 'docs')]);
      await flush(f);
      expect(peek(el)).toBe('docs');
      names.requestPin('a1', 's2');
      await flush(f);
      expect(peek(el), 'asking again never goes back').toBe('docs');
      status(el).click();
      await flush(f);
      expect(peek(el)).toBeNull();
      names.requestPin('other', 's1');
      await flush(f);
      expect(peek(el)).toBeNull();
      expect(api.acpResume?.mock.calls ?? []).toEqual([]);
    });

    it('a finished name being looked at stays past its time, and goes once it is not', async () => {
      const { f, el, names } = await open();
      name(el).click();
      await flush(f);
      vi.useFakeTimers();
      try {
        names.update('a1', [dto('s1', 'tests', done), dto('s2', 'docs', done)]);
        vi.advanceTimersByTime(DONE_MS);
      } finally {
        vi.useRealTimers();
      }
      await flush(f);
      expect(labels(el)).toEqual(['tests, finished']);
      expect(peek(el)).toBe('tests');
      status(el).click();
      await flush(f);
      expect(labels(el)).toEqual([]);
      expect(peek(el)).toBeNull();
    });

    it('focus shows it, leaving returns; the lead scroller is the same element', async () => {
      const { f, el } = await open();
      const body = q(el, '.body');
      name(el).dispatchEvent(new FocusEvent('focus'));
      await flush(f);
      expect(peek(el)).toBe('tests');
      expect(q(el, '.body')).toBe(body);
      expect(body!.hasAttribute('inert')).toBe(true);
      name(el).dispatchEvent(new FocusEvent('blur'));
      await flush(f);
      expect(peek(el)).toBeNull();
      expect(body!.hasAttribute('inert')).toBe(false);
    });

    it('click pins it, another name switches, the status text returns', async () => {
      const { f, el } = await open();
      expect(status(el).tagName).toBe('SPAN');
      name(el).click();
      await flush(f);
      expect(peek(el)).toBe('tests');
      name(el, 1).click();
      await flush(f);
      expect(peek(el)).toBe('docs');
      expect(status(el).tagName).toBe('BUTTON');
      status(el).click();
      await flush(f);
      expect(peek(el)).toBeNull();
      expect(status(el).tagName).toBe('SPAN');
    });

    it('clicking the pinned name again returns', async () => {
      const { f, el } = await open();
      name(el).click();
      name(el).click();
      await flush(f);
      expect(peek(el)).toBeNull();
    });

    it('an idle lead shows "Back to chat" while pinned', async () => {
      const { f, el } = await open({ type: 'ready' });
      name(el).click();
      await flush(f);
      expect(status(el).textContent!.trim()).toBe('Back to chat');
    });

    const shown = (el: HTMLElement, sel: string) => q(el, sel)!.style.display !== 'none';

    it('resting on a name keeps the message box and says it goes to the lead', async () => {
      const { f, el } = await open();
      expect(input(el).placeholder).toBe('Message Claude…');
      name(el).dispatchEvent(new FocusEvent('focus'));
      await flush(f);
      expect(input(el).placeholder).toBe('Message lead…');
      expect(shown(el, '.box')).toBe(true);
      expect(q(el, '.hmx-viewing')).toBeNull();
    });

    it('a click swaps the message box for a read-only line; the draft comes back', async () => {
      const { f, el, api } = await open({ type: 'ready' });
      type(el, 'use the fake clock');
      name(el).click();
      await flush(f);
      expect(q(el, '.hmx-viewing .v-name')!.textContent).toBe('tests');
      expect(shown(el, '.box')).toBe(false);
      expect(shown(el, 'hmx-chat-footer')).toBe(false);
      q(el, '.v-back')!.click();
      await flush(f);
      expect(peek(el)).toBeNull();
      expect(q(el, '.hmx-viewing')).toBeNull();
      expect(shown(el, '.box')).toBe(true);
      expect(input(el).value).toBe('use the fake clock');
      expect(api.acpPrompt).not.toHaveBeenCalled();
    });

    it('Esc goes back and does not stop the lead', async () => {
      const { f, el, api } = await open();
      name(el).click();
      await flush(f);
      q(el, '.v-back')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      await flush(f);
      expect(peek(el)).toBeNull();
      expect(api.acpCancel).not.toHaveBeenCalled();
    });

    it('Stop in the line stops that subagent only, and the chat returns once it stopped', async () => {
      const { f, el, api, names } = await open();
      name(el).click();
      await flush(f);
      q(el, '.v-stop')!.click();
      expect(api.acpCancel.mock.calls).toEqual([['s1']]);
      names.update('a1', [dto('s1', 'tests', done), dto('s2', 'docs')]);
      await flush(f);
      expect(peek(el)).toBeNull();
      expect(shown(el, '.box')).toBe(true);
    });

    it("the lead's permission card brings the message box back", async () => {
      const { f, el, pushState } = await open();
      name(el).click();
      await flush(f);
      pushState({ type: 'permission', request_id: 'r', title: 'Run ls', options: [] });
      await flush(f);
      expect(q(el, '.hmx-viewing')).toBeNull();
      expect(shown(el, '.box')).toBe(true);
    });

    it("the lead's own permission card is never covered", async () => {
      const { f, el, pushState } = await open();
      name(el).click();
      await flush(f);
      pushState({ type: 'permission', request_id: 'r', title: 'Run ls', options: [] });
      await flush(f);
      expect(peek(el)).toBeNull();
      expect(q(el, '.body .permission')).toBeTruthy();
    });

    it('returns when the shown subagent is gone, and stays returned if it comes back', async () => {
      const { f, el, names } = await open();
      name(el).click();
      await flush(f);
      names.update('a1', [dto('s2', 'docs')]);
      await flush(f);
      expect(peek(el)).toBeNull();
      names.update('a1', [dto('s1', 'tests'), dto('s2', 'docs')]);
      await flush(f);
      expect(peek(el)).toBeNull();
    });
  });
});

describe('ChatPaneComponent @ list', () => {
  const found = (path: string, detail = '') => ({ path, detail, dir: path.endsWith('/'), name: path.split('/').filter(Boolean).pop()! + (path.endsWith('/') ? '/' : '') });
  const rows = [found('/p/ui/board/', 'ui'), found('/p/board.ts')];
  const pause = async (f: Parameters<typeof flush>[0]) => {
    await flush(f);
    await new Promise((r) => setTimeout(r, 100));
    await flush(f);
  };
  async function open(value: string, over: Record<string, unknown> = {}) {
    const t = setup({ type: 'ready' }, [], { filesSearch: vi.fn().mockResolvedValue(rows), ...over });
    await flush(t.f);
    type(t.el, value);
    await pause(t.f);
    return t;
  }

  it('Enter adds the row as a chip and takes the @ out of the text', async () => {
    const t = await open('tidy @bo');
    expect(t.api['filesSearch' as keyof typeof t.api]).toHaveBeenCalledWith({ agentId: 'a1' }, 'bo');
    expect(qa(t.el, '.at .row').map((r) => r.textContent!.trim())).toEqual(['board/ui', 'board.ts']);
    key(t.el, 'Enter');
    await flush(t.f);
    expect(inline(t.el)).toEqual(['board/']);
    expect(input(t.el).value).toBe('tidy [@board/](file:///p/ui/board/) ');
    expect(q(t.el, '.at')).toBeNull();
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', 'tidy [@board/](file:///p/ui/board/)', []);
  });

  it('Tab looks inside a folder and adds a file', async () => {
    const t = await open('@bo');
    key(t.el, 'Tab');
    await pause(t.f);
    expect(input(t.el).value).toBe('@ui/board/');
    expect(t.api['filesSearch' as keyof typeof t.api]).toHaveBeenLastCalledWith({ agentId: 'a1' }, 'ui/board/');
    key(t.el, 'ArrowDown');
    key(t.el, 'Tab');
    await flush(t.f);
    expect(inline(t.el)).toEqual(['board.ts']);
  });

  it('Esc closes it, keeps the text and does not stop the turn', async () => {
    const t = await open('@bo');
    t.pushState({ type: 'running' } as AcpTabState);
    await flush(t.f);
    key(t.el, 'Escape');
    await flush(t.f);
    expect(q(t.el, '.at')).toBeNull();
    expect(input(t.el).value).toBe('@bo');
    expect(t.api.acpCancel).not.toHaveBeenCalled();
  });

  it('says when nothing matches, and Enter sends', async () => {
    const t = await open('@bord2', { filesSearch: vi.fn().mockResolvedValue([]) });
    expect(q(t.el, '.at .empty')!.textContent).toBe('Nothing matches “bord2”');
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', '@bord2', []);
  });

  it('drops a late answer to older text, and Enter waits for the newest', async () => {
    const answers: ((r: unknown[]) => void)[] = [];
    const t = await open('@', { filesSearch: vi.fn(() => new Promise((r) => answers.push(r))) });
    answers[0](rows);
    await flush(t.f);
    type(t.el, '@x');
    await pause(t.f);
    type(t.el, '@xy');
    await flush(t.f);
    key(t.el, 'Enter');
    answers[1](rows);
    await pause(t.f);
    expect(inline(t.el)).toEqual([]);
    answers[2]([found('/p/xy.ts')]);
    await flush(t.f);
    expect(inline(t.el)).toEqual(['xy.ts']);
    expect(t.api.acpPrompt).not.toHaveBeenCalled();
  });

  it('stays away when the machine cannot search, and for an email address', async () => {
    const t = await open('@bo', { filesSearch: vi.fn().mockRejectedValue('unknown method') });
    expect(q(t.el, '.at')).toBeNull();
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', '@bo', []);
    type(t.el, 'sam@bo');
    await pause(t.f);
    expect(t.api['filesSearch' as keyof typeof t.api]).toHaveBeenCalledTimes(1);
  });

  describe('agents', () => {
    const team = (): AgentDto[] => [
      agent(),
      { ...agent('running'), id: 'fix', name: 'Fix board' },
      { ...agent('needs_you'), id: 'rel', name: 'Release' },
    ];
    const withTeam = async (value: string, over: Record<string, unknown> = {}) => {
      const t = await open('', { chatCopy: vi.fn().mockResolvedValue('/data/chats/1760000000000000000/Fix board'), ...over });
      TestBed.inject(WorkspaceStore).workspaces.set([{ id: 'w', name: 'hmux', path: '/p', agents: team() } as WorkspaceDto]);
      type(t.el, value);
      await pause(t.f);
      return t;
    };

    it('come first, under a heading, with what they did last', async () => {
      const t = await withTeam('@bo');
      expect(qa(t.el, '.at .heading').map((h) => h.textContent!.trim())).toEqual(['Agents', 'Folders and files']);
      expect(q(t.el, '.at .row .name')!.textContent).toBe('Fix board');
      expect(q(t.el, '.at .row .path')!.textContent).toBe('Edit session.rs');
      type(t.el, '@');
      await pause(t.f);
      expect(qa(t.el, '.at .row .name').slice(0, 3).map((n) => n.textContent)).toEqual(['Release', 'Fix board', 'board/']);
    });

    it('keep the highlight when an agent only changes what it is doing', async () => {
      const t = await withTeam('@bo');
      key(t.el, 'ArrowDown');
      TestBed.inject(WorkspaceStore).patchAgent('fix', { status: 'done', statusChangedMs: 1 });
      await flush(t.f);
      expect(q(t.el, '.at .row.active .name')!.textContent).toBe('board/');
    });

    const picked = '[@Fix board](agent:fix/Fix%20board)';
    const copied = '[@Fix board](file:///data/chats/1760000000000000000/Fix%20board)';

    it('go out as a copy of the chat, linked where they were mentioned', async () => {
      const t = await withTeam('');
      type(t.el, 'do as @bo did');
      input(t.el).select('do as @bo'.length);
      await pause(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(inline(t.el)).toEqual(['Fix board']);
      expect(input(t.el).value).toBe(`do as ${picked} did`);
      expect(t.api['chatCopy' as keyof typeof t.api]).not.toHaveBeenCalled();
      key(t.el, 'Enter');
      await flush(t.f);
      expect(t.api['chatCopy' as keyof typeof t.api]).toHaveBeenCalledWith({ agentId: 'a1' }, 'fix', 'Fix board');
      expect(t.api.acpPrompt).toHaveBeenCalledWith('a1', `do as ${copied} did`, [], ['fix']);
      expect(q(t.el, '.pending')!.textContent).toBe('do as Fix board did');
    });

    describe('of the linked machine', () => {
      const far = { id: 'far', name: 'hmux', path: '/r', connectionId: 'r1', groups: [], agents: [{ ...agent('running'), id: 'x9', name: 'Fix board' }] } as WorkspaceDto;
      const link = { remoteId: 'r1', remoteName: 'Box', remoteWorkspaceId: 'far', remotePath: '/r', autoBringIn: false, pushAfter: false };
      const paired = async (offline: boolean) => {
        const t = await open('', { chatCopy: vi.fn().mockResolvedValue('/data/chats/100000000000000/Fix board · Box') });
        vi.spyOn(TestBed.inject(LinkedService), 'offline').mockReturnValue(offline);
        TestBed.inject(WorkspaceStore).workspaces.set([{ id: 'w', name: 'hmux', path: '/p', agents: team(), groups: [], link }, far]);
        return t;
      };

      it('are listed with its name and go out apart, by their own', async () => {
        const t = await paired(false);
        type(t.el, '@bo');
        await pause(t.f);
        expect(qa(t.el, '.at .row .name').slice(0, 2).map((n) => n.textContent)).toEqual(['Fix board', 'Fix board · Box']);
        key(t.el, 'ArrowDown');
        key(t.el, 'Enter');
        await flush(t.f);
        expect(inline(t.el)).toEqual(['Fix board · Box']);
        key(t.el, 'Enter');
        await flush(t.f);
        expect(t.api['chatCopy' as keyof typeof t.api]).toHaveBeenCalledWith({ agentId: 'a1' }, 'x9', 'Fix board · Box');
        const sent = vi.mocked(t.api.acpPrompt).mock.calls.at(-1)!;
        expect(sent.slice(3)).toEqual([[], [{ id: 'x9', name: 'Fix board' }]]);
      });

      it('are not listed while it can’t be reached', async () => {
        const t = await paired(true);
        type(t.el, '@bo');
        await pause(t.f);
        expect(qa(t.el, '.at .row .name').map((n) => n.textContent)).not.toContain('Fix board · Box');
      });

      it('have their icon and name on a message line, on both machines', async () => {
        await paired(true);
        const linked = TestBed.inject(LinkedService);
        expect(linked.known('w').at(-1)).toMatchObject({ id: 'x9', name: 'Fix board · Box' });
        expect(linked.known('far').map((a) => a.name)).toEqual(['Fix board', 'Claude · Mac', 'Fix board · Mac', 'Release · Mac']);
        expect(linked.mentionable('far').map((a) => a.name)).toEqual(['Fix board']);
      });
    });

    it('stop “sending” when the prompt arrives with the copy’s path', async () => {
      const t = await withTeam('do as @bo');
      key(t.el, 'Enter');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(q(t.el, '.pending')).not.toBeNull();
      t.pushQueue([{ id: 1, text: `do as ${copied}`, files: [] }]);
      await flush(t.f);
      expect(q(t.el, '.pending')).toBeNull();
      const queued = q(t.el, '.q-text')!;
      expect(queued.textContent).toBe('do as Fix board');
      expect(queued.getAttribute('title')).toBe('do as @Fix board');
      expect(q(queued, 'hmx-mention .n')!.textContent).toBe('Fix board');
      expect(q(queued, 'hmx-mention hmx-agent-icon')).not.toBeNull();
    });

    it('are copied once each, and a file keeps its place', async () => {
      const t = await withTeam('');
      type(t.el, `compare ${picked} with [@a.ts](file:///p/a.ts), [@Release](agent:rel/Release) and ${picked}`);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(vi.mocked(t.api.acpPrompt).mock.calls.at(-1)![3]).toEqual(['fix', 'rel']);
      expect(t.api['chatCopy' as keyof typeof t.api]).toHaveBeenCalledTimes(2);
    });

    it('that can’t be read send nothing and give the message back', async () => {
      const t = await withTeam('do as @bo', { chatCopy: vi.fn().mockRejectedValue('it was closed') });
      key(t.el, 'Enter');
      await flush(t.f);
      key(t.el, 'Enter');
      await flush(t.f);
      expect(t.api.acpPrompt).not.toHaveBeenCalled();
      expect(input(t.el).value).toBe(`do as ${picked}`);
      expect(inline(t.el)).toEqual(['Fix board']);
      expect(q(t.el, '.notice')!.textContent).toContain('Not sent. Couldn’t read Fix board’s chat: it was closed');
    });

    it('keep their link when the queued message is edited', async () => {
      const t = await withTeam('');
      t.pushQueue([{ id: 1, text: `do as ${copied} soon`, files: [] }]);
      await flush(t.f);
      q(t.el, '.q-edit')!.click();
      await flush(t.f);
      const field = q(t.el, '.q-field') as HTMLTextAreaElement;
      expect(field.value).toBe('do as @Fix board soon');
      field.value = 'do as @Fix board now';
      field.dispatchEvent(new Event('input'));
      field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
      await flush(t.f);
      expect(t.api['acpEndEdit' as keyof typeof t.api]).toHaveBeenCalledWith('a1', 1, `do as ${copied} now`);
    });

    it('are still offered when the machine cannot search files', async () => {
      const t = await withTeam('@bo', { filesSearch: vi.fn().mockRejectedValue('unknown method') });
      expect(qa(t.el, '.at .row .name').map((n) => n.textContent)).toEqual(['Fix board']);
    });

    it('stay in the words when a page takes the draft', async () => {
      const t = await withTeam('do as @bo');
      key(t.el, 'Enter');
      await flush(t.f);
      expect(t.f.componentInstance.pane().takeDraft()).toEqual({ text: 'do as [@Fix board](agent:fix/Fix%20board)', files: [] });
    });
  });

  it('works in a Codex tab', async () => {
    const t = await open('');
    t.f.componentInstance.agent.set({ ...agent(), acpAgent: 'codex' });
    await flush(t.f);
    type(t.el, '@bo');
    await pause(t.f);
    expect(qa(t.el, '.at .row').length).toBe(2);
  });
});

describe('ChatPaneComponent: a tab whose Claude runs on a Mac', () => {
  const mine = { appId: 'app-1', name: 'Studio' };
  async function open(state: AcpTabState, runOn = mine, over: Record<string, unknown> = {}) {
    const t = setup(state, [], over);
    const here = TestBed.inject(ClaudeHere);
    here.install.set({ id: 'app-1', name: 'Studio' });
    t.f.componentInstance.agent.set({ ...agent(), runOn });
    await flush(t.f);
    const send = async (text: string) => {
      type(t.el, text);
      await flush(t.f);
      input(t.el).el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
      await flush(t.f);
    };
    const notice = () => q(t.el, '.notice')?.textContent?.replace(/\s+/g, ' ').trim() ?? '';
    return { ...t, here, send, notice };
  }

  it('says which Mac it waits for', async () => {
    const t = await open({ type: 'waiting_for_app', name: 'Studio' });
    expect(q(t.el, '.n-title')!.textContent).toBe('Waiting for Studio');
    expect(q(t.el, '.n-text')!.textContent).toBe('Claude runs on Studio. Send a message to carry on once it is connected.');
  });

  it('does not offer /clear, which only a local tab can have', async () => {
    const commands = ['clear', 'compact'].map((name) => ({ name, description: name }));
    const t = await open({ type: 'ready' }, mine, { acpCommands: vi.fn().mockResolvedValue(commands) });
    type(t.el, '/');
    await flush(t.f);
    const offered = () => qa(t.el, '[role=option]').map((r) => r.getAttribute('data-id'));
    expect(offered()).toContain('cmd:compact');
    expect(offered()).not.toContain('cmd:clear');
    t.f.componentInstance.agent.set(agent());
    await flush(t.f);
    expect(offered()).toContain('cmd:clear');
  });

  it('leaves a message the runtime holds out of the box', async () => {
    const t = await open({ type: 'waiting_for_app', name: 'Studio' });
    await t.send('carry on');
    expect(q(t.el, '.pending')).not.toBeNull();
    t.pushState({ type: 'waiting_for_app', name: 'Studio' });
    await flush(t.f);
    expect(q(t.el, '.pending')).toBeNull();
    expect(input(t.el).value).toBe('');
  });

  it('shows the detail of a crash here, though the remote shows it waiting', async () => {
    const t = await open({ type: 'waiting_for_app', name: 'Studio' });
    t.here.fail('a1', { reason: 'crashed', detail: 'boom at line 3' });
    await flush(t.f);
    expect(q(t.el, '.n-title')!.textContent).toBe('Claude stopped.');
    expect(q(t.el, '.n-detail pre')!.textContent).toBe('boom at line 3');
    expect(q(t.el, '.notice .restart')).toBeNull();
    t.pushState({ type: 'crashed', stderr_tail: 'Claude stopped on Studio. The details are shown there.' });
    await flush(t.f);
    expect(q(t.el, '.n-detail pre')!.textContent).toBe('boom at line 3');
    expect(q(t.el, '.notice .restart')).not.toBeNull();
    t.pushState({ type: 'running' });
    await flush(t.f);
    expect(q(t.el, '.notice')).toBeNull();
  });

  it('shows why it could not start', async () => {
    const t = await open({ type: 'starting' });
    t.here.fail('a1', { reason: 'start', detail: 'no such remote' });
    await flush(t.f);
    expect(q(t.el, '.n-title')!.textContent).toBe("Claude couldn't start on this Mac.");
    expect(q(t.el, '.n-text')!.textContent).toBe('Send a message to try again.');
    expect(q(t.el, '.n-detail pre')!.textContent).toBe('no such remote');
  });

  it('a message after a failed start keeps why it failed', async () => {
    const t = await open({ type: 'waiting_for_app', name: 'Studio' });
    t.here.fail('a1', { reason: 'start', detail: 'no such remote' });
    await t.send('again');
    t.pushState({ type: 'waiting_for_app', name: 'Studio' });
    await flush(t.f);
    expect(q(t.el, '.n-title')!.textContent).toBe("Claude couldn't start on this Mac.");
  });

  it('ignores a state a remote sends malformed', async () => {
    const t = await open({ type: 'waiting_for_app', name: 'Studio' });
    for (const bad of [undefined, null, {}]) expect(() => t.pushState(bad as never)).not.toThrow();
    await flush(t.f);
    expect(q(t.el, '.n-title')!.textContent).toBe('Waiting for Studio');
  });

  it('says when Claude Code is missing here', async () => {
    const t = await open({ type: 'crashed', stderr_tail: "Claude Code isn't installed on Studio." });
    t.here.fail('a1', { reason: 'not_installed' });
    await flush(t.f);
    expect(t.notice()).toContain("Claude Code isn't installed on this Mac.");
    expect(t.notice()).not.toContain('Restart');
  });

  it.each<[AcpTabState, string]>([
    [{ type: 'not_logged_in' }, "Claude isn't logged in on this Mac."],
    [{ type: 'waiting_for_app', name: 'Studio' }, 'Waiting for Studio'],
    [{ type: 'crashed', stderr_tail: '' }, 'Claude stopped.'],
    [{ type: 'starting' }, 'This Mac lost its connection to the remote.'],
  ])('a lost link gives way to what the tab itself says: %o', async (state, title) => {
    const t = await open(state);
    t.here.fail('a1', { reason: 'link_lost' });
    await flush(t.f);
    expect(q(t.el, '.n-title')!.textContent).toBe(title);
    expect(q(t.el, '.notice button') !== null).toBe(state.type === 'not_logged_in' || state.type === 'crashed');
  });

  it('a signed-out tab only sends: the runtime starts its Claude again', async () => {
    const t = await open({ type: 'not_logged_in' });
    expect(t.notice()).toContain("Claude isn't logged in on this Mac.");
    q(t.el, '.notice button')!.click();
    expect(t.f.componentInstance.logins).toBe(1);
    await t.send('one');
    await t.send('two');
    expect(t.api.acpPrompt.mock.calls).toEqual([['a1', 'one', []], ['a1', 'two', []]]);
    expect(t.api.acpReload).not.toHaveBeenCalled();
  });

  it("in another Mac's app, names that Mac and offers no sign-in", async () => {
    const t = await open({ type: 'not_logged_in' }, { appId: 'app-2', name: 'Laptop' });
    expect(t.notice()).toContain("Claude isn't logged in on Laptop.");
    expect(q(t.el, '.notice button')).toBeNull();
    t.here.fail('a1', { reason: 'crashed', detail: 'not for this Mac' });
    await t.send('/login');
    expect(t.api.authLogin).not.toHaveBeenCalled();
    expect(t.notice()).not.toContain('not for this Mac');
  });

  it('a local tab that is not logged in sends without restarting', async () => {
    const t = setup({ type: 'not_logged_in' });
    await flush(t.f);
    type(t.el, 'hi');
    await flush(t.f);
    key(t.el, 'Enter');
    await flush(t.f);
    expect(t.api.acpPrompt).toHaveBeenCalled();
    expect(t.api.acpReload).not.toHaveBeenCalled();
  });
});
