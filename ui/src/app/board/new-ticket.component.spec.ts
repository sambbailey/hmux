import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, TicketDto } from '../api.service';
import { VoiceService } from '../voice.service';
import { FakeVoiceApi, fakeVoice } from '../voice.testing';
import { BoardService } from './board.service';
import { NewTicketComponent, ticketTitle } from './new-ticket.component';

function ticket(id = 7): TicketDto {
  return { id, title: 't', state: 'backlog' } as TicketDto;
}

async function setup(create?: () => Promise<TicketDto>, voice?: VoiceService) {
  localStorage.clear();
  const api = {
    ticketCreate: vi.fn(create ?? (async () => ticket())),
    onFileDrop: vi.fn(async () => () => {}),
    imagePreview: vi.fn(async () => ''),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }, ...(voice ? [{ provide: VoiceService, useValue: voice }] : [])] });
  const board = TestBed.inject(BoardService);
  const f = TestBed.createComponent(NewTicketComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('workspaceName', 'agmen');
  const created = vi.fn();
  f.componentInstance.created.subscribe(created);
  f.detectChanges();
  await f.whenStable();
  return { f, el: f.nativeElement as HTMLElement, api, board, created };
}

const type = (el: HTMLElement, text: string) => {
  const ta = el.querySelector('textarea') as HTMLTextAreaElement;
  ta.value = text;
  ta.dispatchEvent(new Event('input'));
  return ta;
};
const key = (ta: HTMLElement, meta = false) => ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', metaKey: meta, bubbles: true, cancelable: true }));

describe('ticketTitle', () => {
  it('uses the first line', () => expect(ticketTitle('add commands\nmore text')).toBe('add commands'));
  it('cuts long text at 60 chars on a word boundary', () => {
    const t = ticketTitle('add commands to the workspaces so it can run web, api, all the different commands to run stuff');
    expect(t).toBe('add commands to the workspaces so it can run web, api, all');
  });
  it('hard-cuts a single long word', () => expect(ticketTitle('x'.repeat(80))).toBe('x'.repeat(60)));
});

describe('NewTicketComponent', () => {
  it('enter_creates_naming_draft_and_emits_plan_true', async () => {
    const { f, el, api, created, board } = await setup();
    board.patchDraft('w1', { screenshots: ['/a.png'] });
    f.detectChanges();
    key(type(el, 'add a button\nto the toolbar'));
    await f.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'add a button', 'add a button\nto the toolbar', '', ['/a.png'], true, 'task', undefined, true);
    expect(created).toHaveBeenCalledWith({ id: 7, plan: true });
    expect(board.draft('w1')).toEqual({ description: '', screenshots: [] });
  });

  it('cmd_enter_splits_first_line_title_and_emits_plan_false', async () => {
    const { f, el, api, created } = await setup();
    key(type(el, '\nFix poster cache\n  Posters go stale after a rescan.\n'), true);
    await f.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Fix poster cache', 'Posters go stale after a rescan.', '', [], true);
    expect(created).toHaveBeenCalledWith({ id: 7, plan: false });
  });

  it('double_enter_creates_once', async () => {
    let resolve!: (t: TicketDto) => void;
    const { f, el, api } = await setup(() => new Promise<TicketDto>((r) => (resolve = r)));
    const ta = type(el, 'add a button');
    key(ta);
    key(ta);
    key(ta, true);
    resolve(ticket());
    await f.whenStable();
    expect(api.ticketCreate).toHaveBeenCalledTimes(1);
  });

  it('empty text creates nothing', async () => {
    const { f, el, api } = await setup();
    key(type(el, '   '));
    await f.whenStable();
    expect(api.ticketCreate).not.toHaveBeenCalled();
  });

  it('footer_reads_plan_create_esc', async () => {
    const { el } = await setup();
    const foot = el.querySelector('.foot')!.textContent!.replace(/\s+/g, ' ');
    expect(foot).toContain('plan with Claude');
    expect(foot).toContain('create as is');
    expect(foot).toContain('esc');
    expect((el.querySelector('textarea') as HTMLTextAreaElement).placeholder).toBe('What needs to happen?');
  });

  it('Escape emits closed and keeps the text', async () => {
    const { f, el, board } = await setup();
    const closed = vi.fn();
    f.componentInstance.closed.subscribe(closed);
    const ta = type(el, 'half a thought');
    ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    expect(closed).toHaveBeenCalled();
    expect(board.draft('w1').description).toBe('half a thought');
  });

  it('shows the create error', async () => {
    const { f, el, created } = await setup(async () => { throw new Error('no board'); });
    key(type(el, 'x'));
    await f.whenStable();
    f.detectChanges();
    expect(el.textContent).toContain('no board');
    expect(created).not.toHaveBeenCalled();
  });

  describe('voice', () => {
    const hold = (ta: HTMLElement) => ta.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', code: 'Space', altKey: true, bubbles: true, cancelable: true }));
    const release = (ta: HTMLElement) => ta.dispatchEvent(new KeyboardEvent('keyup', { key: ' ', code: 'Space', bubbles: true }));
    let v: { api: FakeVoiceApi; voice: VoiceService };

    beforeEach(async () => {
      v = await fakeVoice();
    });

    it('shows the mic pill in the footer', async () => {
      const { f, el } = await setup(undefined, v.voice);
      f.detectChanges();
      expect(el.querySelector('.foot hmx-voice-pill button[aria-label="Dictate"]')).not.toBeNull();
    });

    it('holding opt-space streams words into the box after what was typed; release stops', async () => {
      const { f, el, board } = await setup(undefined, v.voice);
      const ta = type(el, 'Invite users:');
      ta.setSelectionRange(13, 13);
      hold(ta);
      await f.whenStable();
      expect(v.api.calls).toEqual(['start']);
      v.api.emit({ t: 'text', settled: 'send a link', volatile: 'to set' });
      f.detectChanges();
      expect(board.draft('w1').description).toBe('Invite users: send a link to set');
      release(ta);
      expect(v.api.calls).toEqual(['start', 'stop']);
      v.api.emit({ t: 'text', settled: 'send a link to set a password', volatile: '' });
      v.api.emit({ t: 'ended' });
      f.detectChanges();
      expect(board.draft('w1').description).toBe('Invite users: send a link to set a password');
    });

    it('Esc while dictating takes the words back out and keeps the box open', async () => {
      const { f, el, board } = await setup(undefined, v.voice);
      const closed = vi.fn();
      f.componentInstance.closed.subscribe(closed);
      const ta = type(el, 'Fix it');
      hold(ta);
      await f.whenStable();
      v.api.emit({ t: 'text', settled: 'oops', volatile: '' });
      f.detectChanges();
      ta.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      v.api.emit({ t: 'ended' });
      f.detectChanges();
      expect(board.draft('w1').description).toBe('Fix it');
      expect(closed).not.toHaveBeenCalled();
    });

    it('Enter while dictating stops and creates with the words so far', async () => {
      const { f, el, api } = await setup(undefined, v.voice);
      const ta = type(el, '');
      hold(ta);
      await f.whenStable();
      v.api.emit({ t: 'text', settled: 'add a rescan button', volatile: '' });
      f.detectChanges();
      key(ta);
      await f.whenStable();
      expect(v.api.calls).toContain('stop');
      expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'add a rescan button', 'add a rescan button', '', [], true, 'task', undefined, true);
    });
  });
});
