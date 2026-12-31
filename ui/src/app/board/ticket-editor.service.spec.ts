import { TestBed } from '@angular/core/testing';
import { HmuxApi, TicketDto } from '../api.service';
import { BoardService } from './board.service';
import { ChatDrafts } from '../chat-pane.component';
import { AUTOSAVE_MS, TicketEditorService, splitChips } from './ticket-editor.service';
import { NEW_TICKET, TICKET_TABS_STORAGE, TicketTabsService } from './ticket-tabs.service';

const WS = 'w1';

function dto(over: Partial<TicketDto> = {}): TicketDto {
  return { id: 7, title: 'Snooze', description: 'old', acceptance: '', state: 'backlog', proposed: true, updatedMs: 100, screenshots: [], ...over } as TicketDto;
}

/** A promise settled by hand. */
function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((a, b) => ((resolve = a), (reject = b)));
  return { promise, resolve, reject };
}

describe('TicketEditorService', () => {
  const api = {
    ticketCreate: vi.fn(),
    ticketUpdate: vi.fn(),
    ticketPark: vi.fn(),
    imagePreview: vi.fn(async (path: string) => `data:image/png;base64,${btoa(path)}`),
    savePastedImage: vi.fn(async (data: string) => `/there/${atob(data).split('/').pop()}`),
  };
  let editor: TicketEditorService;
  let board: BoardService;
  let tabs: TicketTabsService;

  const tick = (ms = AUTOSAVE_MS) => vi.advanceTimersByTimeAsync(ms);

  beforeEach(() => {
    vi.useFakeTimers();
    localStorage.clear();
    api.ticketCreate.mockReset().mockImplementation(async (_ws: string, title: string, description: string, acceptance: string, screenshots: string[]) => dto({ id: 7, title, description, acceptance, screenshots: screenshots.map((_, i) => `/stored/${i}.png`) }));
    api.ticketUpdate.mockReset().mockResolvedValue(undefined);
    api.ticketPark.mockReset().mockResolvedValue(undefined);
    TestBed.configureTestingModule({
      providers: [
        { provide: HmuxApi, useValue: api },
        { provide: TICKET_TABS_STORAGE, useValue: localStorage },
      ],
    });
    editor = TestBed.inject(TicketEditorService);
    board = TestBed.inject(BoardService);
    tabs = TestBed.inject(TicketTabsService);
  });
  afterEach(() => vi.useRealTimers());

  const blank = (ws = WS) => {
    tabs.openNew(ws);
    return editor.session(ws, NEW_TICKET);
  };
  const saved = (over: Partial<TicketDto> = {}) => {
    tabs.open(WS, 7);
    const s = editor.session(WS, 7);
    s.sync(dto(over));
    return s;
  };

  it('takes a blank page’s screenshots and unsent message to the other machine', async () => {
    blank().setScreenshots(['/here/a.png']);
    TestBed.inject(ChatDrafts).set(tabs.keyOf(WS, NEW_TICKET), 'look at this');
    await editor.carryBlank(WS, 'far');
    expect(api.imagePreview).toHaveBeenCalledWith('/here/a.png', { workspaceId: WS });
    expect(api.savePastedImage).toHaveBeenCalledWith(btoa('/here/a.png'), 'image/png', { workspaceId: 'far' });
    expect(editor.session('far', NEW_TICKET).screenshots()).toEqual(['/there/a.png']);
    expect(TestBed.inject(ChatDrafts).get(tabs.keyOf('far', NEW_TICKET))).toBe('look at this');
    expect(board.draft(WS).screenshots).toEqual([]);
    expect(api.ticketCreate).not.toHaveBeenCalled();
  });

  it('carries a moved ticket’s message when its picture can’t be read', async () => {
    api.imagePreview.mockRejectedValueOnce(new Error('gone'));
    const drafts = TestBed.inject(ChatDrafts);
    saved();
    drafts.set(tabs.keyOf(WS, 7), 'look at this');
    drafts.setFiles(tabs.keyOf(WS, 7), ['/here/a.png', '/here/notes.txt']);
    await editor.carryMessage({ ws: WS, id: 7 }, { ws: 'far', id: 1004 });
    expect(drafts.get(tabs.keyOf('far', 1004))).toBe('look at this');
    expect(drafts.files(tabs.keyOf('far', 1004))).toEqual(['/here/notes.txt']);
  });

  it('keeps the blank page when a screenshot can’t be copied, and says so', async () => {
    api.imagePreview.mockRejectedValueOnce(new Error('gone'));
    blank().setScreenshots(['/here/a.png']);
    TestBed.inject(ChatDrafts).set(tabs.keyOf(WS, NEW_TICKET), 'look at this');
    await expect(editor.carryBlank(WS, 'far')).rejects.toThrow('Couldn’t copy a picture');
    expect(board.draft(WS).screenshots).toEqual(['/here/a.png']);
    expect(TestBed.inject(ChatDrafts).get(tabs.keyOf(WS, NEW_TICKET))).toBe('look at this');
    expect(TestBed.inject(ChatDrafts).get(tabs.keyOf('far', NEW_TICKET))).toBe('');
  });

  it('a blank page with no words creates nothing', async () => {
    const s = blank();
    s.set('title', '  ');
    await tick();
    expect(await s.flush()).toBeNull();
    expect(api.ticketCreate).not.toHaveBeenCalled();
    expect(s.state()).toBe('blank');
  });

  it('is created once at the first pause, and its tab becomes the ticket', async () => {
    const s = blank();
    const key = tabs.keyOf(WS, NEW_TICKET);
    s.set('title', 'Snooze');
    await tick(AUTOSAVE_MS - 1);
    expect(api.ticketCreate).not.toHaveBeenCalled();
    await tick(1);
    expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith(WS, 'Snooze', '', '', [], true);
    expect(tabs.tabs(WS)).toEqual([7]);
    expect(tabs.keyOf(WS, 7)).toBe(key);
    expect(board.draft(WS).title).toBe('');
    expect(s.id()).toBe(7);
    expect(s.state()).toBe('saved');
    expect(editor.session(WS, 7)).toBe(s);
  });

  it('words typed while it is being created go out as one update to the same ticket', async () => {
    const d = deferred<TicketDto>();
    api.ticketCreate.mockReturnValue(d.promise);
    const s = blank();
    s.set('title', 'Snooze');
    await tick();
    s.set('title', 'Snooze a toast');
    s.set('description', 'for ten minutes');
    await tick();
    expect(api.ticketCreate).toHaveBeenCalledTimes(1);
    expect(api.ticketUpdate).not.toHaveBeenCalled();
    d.resolve(dto());
    await tick(0);
    expect(api.ticketCreate).toHaveBeenCalledTimes(1);
    expect(api.ticketUpdate).toHaveBeenCalledExactlyOnceWith(WS, 7, { title: 'Snooze a toast', description: 'for ten minutes' });
    expect(s.text()).toEqual({ title: 'Snooze a toast', description: 'for ten minutes', acceptance: '' });
  });

  it('a detail with no title gets one from its first line', async () => {
    const s = blank();
    s.set('description', 'Snooze a toast\nfor ten minutes');
    await tick();
    expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith(WS, 'Snooze a toast', 'Snooze a toast\nfor ten minutes', '', [], true);
    expect(s.text().title).toBe('Snooze a toast');
  });

  it('never fills in the title under the caret', async () => {
    const s = blank();
    s.set('description', 'Snooze a toast');
    s.focus('title');
    await tick();
    expect(s.text().title).toBe('');
    s.focus(null);
    expect(s.text().title).toBe('Snooze a toast');
  });

  it('a cleared title comes back on blur and is never saved empty', async () => {
    const s = saved();
    s.focus('title');
    s.set('title', '');
    await tick();
    expect(api.ticketUpdate).not.toHaveBeenCalled();
    s.set('description', 'new');
    await tick();
    expect(api.ticketUpdate).toHaveBeenCalledExactlyOnceWith(WS, 7, { description: 'new' });
    s.focus(null);
    expect(s.text().title).toBe('Snooze');
  });

  it('leaving a field saves it at once', async () => {
    const s = saved();
    s.focus('description');
    s.set('description', 'new');
    s.focus(null);
    await tick(0);
    expect(api.ticketUpdate).toHaveBeenCalledExactlyOnceWith(WS, 7, { description: 'new' });
  });

  it('a failed create keeps the words and the stored draft, and can be retried', async () => {
    api.ticketCreate.mockRejectedValueOnce('disk full');
    const s = blank();
    s.set('title', 'Snooze');
    await tick();
    expect(s.state()).toBe('failed');
    expect(s.error()).toBe('disk full');
    expect(s.text().title).toBe('Snooze');
    expect(board.draft(WS).title).toBe('Snooze');
    expect(tabs.tabs(WS)).toEqual([NEW_TICKET]);
    expect(await s.flush()).toBe(7);
    expect(s.state()).toBe('saved');
    expect(s.error()).toBe('');
  });

  it('Claude’s edits show, except in the field with the caret or with unsaved words', () => {
    const s = saved();
    s.focus('description');
    s.set('acceptance', 'mine');
    s.sync(dto({ title: 'Named', description: 'theirs', acceptance: 'theirs', updatedMs: 200 }));
    expect(s.text()).toEqual({ title: 'Named', description: 'old', acceptance: 'mine' });
    s.focus(null);
    expect(s.text().description).toBe('theirs');
  });

  it('the owner’s typing beats an edit held back from the field with the caret', async () => {
    const s = saved();
    s.focus('description');
    s.sync(dto({ description: 'theirs', updatedMs: 200 }));
    s.set('description', 'mine');
    s.focus(null);
    await tick(0);
    expect(s.text().description).toBe('mine');
    expect(api.ticketUpdate).toHaveBeenCalledExactlyOnceWith(WS, 7, { description: 'mine' });
  });

  it('an older board list arriving after a save does not put old words back', async () => {
    const s = saved();
    s.set('description', 'new');
    await tick();
    s.sync(dto({ description: 'old', updatedMs: 100 }));
    expect(s.text().description).toBe('new');
    s.sync(dto({ description: 'theirs', updatedMs: 300 }));
    expect(s.text().description).toBe('theirs');
  });

  it('editing a queued ticket takes it out of the queue first', async () => {
    const s = saved({ proposed: false });
    s.set('description', 'new');
    await tick();
    expect(api.ticketPark).toHaveBeenCalledExactlyOnceWith(WS, 7);
    expect(api.ticketPark.mock.invocationCallOrder[0]).toBeLessThan(api.ticketUpdate.mock.invocationCallOrder[0]);
    s.set('description', 'newer');
    await tick();
    expect(api.ticketPark).toHaveBeenCalledTimes(1);
  });

  it.each([
    ['the save', () => api.ticketUpdate.mockRejectedValue('T-7 is in_progress; only backlog tickets can be edited')],
    ['taking it out of the queue', () => api.ticketPark.mockRejectedValue('T-7 has already started')],
  ])('if it started before %s, the unsaved words move to a blank tab', async (_, fail) => {
    fail();
    const s = saved({ proposed: false });
    s.set('description', 'mine');
    await tick();
    expect(board.draft(WS)).toEqual({ title: '', description: 'mine', acceptance: '', screenshots: [] });
    expect(tabs.tabs(WS)).toEqual([7, NEW_TICKET]);
    expect(editor.session(WS, NEW_TICKET).text().description).toBe('mine');
    expect(s.text().description).toBe('old');
    expect(s.state()).toBe('saved');
  });

  it('words moved to a blank tab never replace what is already there', async () => {
    const b = blank();
    api.ticketCreate.mockRejectedValue('offline');
    b.set('description', 'other idea');
    api.ticketUpdate.mockRejectedValue('only backlog tickets can be edited');
    const s = saved();
    s.set('description', 'mine');
    await tick();
    expect(b.text().description).toBe('other idea\n\nmine');
  });

  it('a pause that ends in another workspace still saves to the right one', async () => {
    const s = blank('w1');
    s.set('title', 'Snooze');
    tabs.hide();
    blank('w2');
    await tick();
    expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith('w1', 'Snooze', '', '', [], true);
    expect(tabs.tabs('w1')).toEqual([7]);
    expect(tabs.tabs('w2')).toEqual([NEW_TICKET]);
  });

  it('a blank page opens with the words kept from before', () => {
    board.patchDraft(WS, { description: 'from the old box', screenshots: ['/a.png'] });
    const s = blank();
    expect(s.text().description).toBe('from the old box');
    expect(s.screenshots()).toEqual(['/a.png']);
  });

  describe('screenshots', () => {
    it('go on the ticket when it is created, and show as stored', async () => {
      const s = blank();
      s.setScreenshots(['/a.png']);
      await tick();
      expect(api.ticketCreate).not.toHaveBeenCalled();
      s.set('title', 'Snooze');
      await tick();
      expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith(WS, 'Snooze', '', '', ['/a.png'], true);
      expect(s.screenshots()).toEqual(['/stored/0.png']);
    });

    it('added later are saved as the whole new list', async () => {
      const s = saved({ screenshots: ['/stored/0.png'] });
      s.setScreenshots(['/stored/0.png', '/b.png']);
      await tick();
      expect(api.ticketUpdate).toHaveBeenCalledExactlyOnceWith(WS, 7, { screenshots: ['/stored/0.png', '/b.png'] });
      s.sync(dto({ screenshots: ['/stored/0.png', '/stored/1.png'], updatedMs: 200 }));
      expect(s.screenshots()).toEqual(['/stored/0.png', '/stored/1.png']);
    });
  });

  describe('closing', () => {
    it('a blank page with only a message to Claude keeps it as a ticket', async () => {
      blank();
      await editor.closeBlank(WS, 'an idea');
      expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith(WS, 'an idea', 'an idea', '', [], true);
      expect(tabs.tabs(WS)).toEqual([]);
    });

    it('a blank page with nothing in it leaves nothing behind', async () => {
      blank();
      await editor.closeBlank(WS, ' ');
      expect(api.ticketCreate).not.toHaveBeenCalled();
      expect(tabs.tabs(WS)).toEqual([]);
    });

    it('unsaved words are saved first, without waiting for the pause', async () => {
      const s = saved();
      s.set('description', 'new');
      await editor.close(WS, 7);
      expect(api.ticketUpdate).toHaveBeenCalledExactlyOnceWith(WS, 7, { description: 'new' });
      expect(tabs.tabs(WS)).toEqual([]);
      expect(editor.session(WS, 7)).not.toBe(s);
    });

    it('keeps an unsent image even with no message', async () => {
      const s = blank();
      s.set('title', 'Snooze');
      await editor.closeBlank(WS, '', ['/a.png']);
      expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith(WS, 'Snooze', '', '', ['/a.png'], true);
    });

    it('keeps a file by its path and an agent by its name', async () => {
      blank();
      await editor.closeBlank(WS, 'an idea [@Board](agent:a1/Board)', ['/a.png', '/r/x.ts']);
      expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith(WS, 'an idea @Board', 'an idea @Board\n\n/r/x.ts', '', ['/a.png'], true);
    });

    it('brings an older hmux’s stored agent back as a link', () => {
      localStorage.setItem(`hmux.ticketMessage.${WS}.0`, JSON.stringify({ text: 'ask', files: ['agent:a1/Board', '/a.png'] }));
      blank();
      const key = tabs.keyOf(WS, 0);
      expect(TestBed.inject(ChatDrafts).get(key)).toBe('ask [@Board](agent:a1/Board)');
      expect(TestBed.inject(ChatDrafts).files(key)).toEqual(['/a.png']);
    });

    it('keeps an agent on its own by name', async () => {
      blank();
      await editor.closeBlank(WS, '[@Board](agent:a1/Board)');
      expect(api.ticketCreate.mock.calls[0][2]).toBe('@Board');
    });

    it('does not repeat a message that is already the detail', async () => {
      const wait = deferred<TicketDto>();
      api.ticketCreate.mockReturnValue(wait.promise);
      const s = blank();
      const made = s.createForPlan('an idea', []);
      await tick(0);
      const closed = editor.closeBlank(WS, 'an idea');
      wait.resolve(dto({ title: 'an idea', description: 'an idea' }));
      await made;
      await closed;
      expect(api.ticketUpdate).not.toHaveBeenCalled();
    });

    it('the tab stays open when its words cannot be saved', async () => {
      api.ticketCreate.mockRejectedValue('disk full');
      const s = blank();
      s.set('title', 'Snooze');
      await editor.closeBlank(WS, '');
      expect(tabs.tabs(WS)).toEqual([NEW_TICKET]);
      expect(s.state()).toBe('failed');
    });
  });

  describe('an unsent message to Claude', () => {
    const relaunch = () => {
      TestBed.resetTestingModule();
      TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }, { provide: TICKET_TABS_STORAGE, useValue: localStorage }] });
      editor = TestBed.inject(TicketEditorService);
      tabs = TestBed.inject(TicketTabsService);
      return TestBed.inject(ChatDrafts);
    };

    it('is there after a relaunch, with the blank tab', () => {
      blank();
      const drafts = TestBed.inject(ChatDrafts);
      drafts.set(tabs.keyOf(WS, NEW_TICKET), 'an idea');
      drafts.setFiles(tabs.keyOf(WS, NEW_TICKET), ['/a.png']);
      const next = relaunch();
      editor.restore(WS);
      expect(tabs.tabs(WS)).toEqual([NEW_TICKET]);
      editor.session(WS, NEW_TICKET);
      expect(next.get(tabs.keyOf(WS, NEW_TICKET))).toBe('an idea');
      expect(next.files(tabs.keyOf(WS, NEW_TICKET))).toEqual(['/a.png']);
    });

    it('goes with the ticket once the page has one', async () => {
      const s = blank();
      TestBed.inject(ChatDrafts).set(tabs.keyOf(WS, NEW_TICKET), 'an idea');
      s.set('title', 'Snooze');
      await tick();
      const next = relaunch();
      editor.session(WS, NEW_TICKET);
      editor.session(WS, 7);
      expect(next.get(tabs.keyOf(WS, NEW_TICKET))).toBe('');
      expect(next.get(tabs.keyOf(WS, 7))).toBe('an idea');
    });

    it('is gone once sent', () => {
      blank();
      const drafts = TestBed.inject(ChatDrafts);
      const key = tabs.keyOf(WS, NEW_TICKET);
      drafts.set(key, 'an idea');
      drafts.set(key, '');
      relaunch();
      editor.restore(WS);
      expect(tabs.tabs(WS)).toEqual([]);
    });
  });

  it('saves without the pause when the window is left', async () => {
    const s = saved();
    s.set('description', 'new');
    window.dispatchEvent(new Event('blur'));
    await tick(0);
    expect(api.ticketUpdate).toHaveBeenCalledExactlyOnceWith(WS, 7, { description: 'new' });
  });

  describe('createForPlan', () => {
    it('on a blank page makes the message the detail, for Claude to name', async () => {
      const s = blank();
      s.setScreenshots(['/a.png']);
      expect(await s.createForPlan('Let me snooze it\nplease', ['/b.png'])).toBe(7);
      expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith(WS, 'Let me snooze it', 'Let me snooze it\nplease', '', ['/a.png', '/b.png'], true, 'task', undefined, true);
      expect(tabs.tabs(WS)).toEqual([7]);
      await tick();
      expect(api.ticketUpdate).not.toHaveBeenCalled();
    });

    it('adds files by path, once, and names a mentioned agent', async () => {
      const s = blank();
      await s.createForPlan('Work on [@a.ts](file:///r/a.ts) with [@Board](agent:a1/Board)', ['/r/x.ts', '/r/docs/']);
      expect(s.text().description).toBe('Work on /r/a.ts with @Board\n\n/r/x.ts\n/r/docs/');
      expect(s.screenshots()).toEqual([]);
    });

    it('a mentioned picture goes with the ticket’s images, its path where it was', async () => {
      const s = blank();
      await s.createForPlan('see [@shot.png](file:///r/shot.png) now', []);
      expect(s.text().description).toBe('see /r/shot.png now');
      expect(s.screenshots()).toEqual(['/stored/0.png']);
    });

    it('files alone make a ticket', async () => {
      const s = blank();
      expect(await s.createForPlan('', ['/r/x.ts'])).toBe(7);
      expect(s.text().description).toBe('/r/x.ts');
    });

    it('one image alone makes a ticket too', async () => {
      const s = blank();
      expect(await s.createForPlan('', ['/r/shot.png'])).toBe(7);
      expect(s.text().description).toBe('/r/shot.png');
    });

    it('an image there is no room for goes by path', async () => {
      const s = blank();
      s.setScreenshots(['/1.png', '/2.png', '/3.png', '/4.png']);
      await s.createForPlan('Look', ['/5.png', '/6.png']);
      expect(s.text().description).toBe('Look\n\n/6.png');
    });

    it('with words on the page saves those and leaves the message to the chat', async () => {
      const s = blank();
      s.set('title', 'Snooze');
      expect(await s.createForPlan('ten minutes', [])).toBe(7);
      expect(api.ticketCreate).toHaveBeenCalledExactlyOnceWith(WS, 'Snooze', '', '', [], true);
    });

    it('takes a queued ticket out of the queue', async () => {
      const s = saved({ proposed: false });
      expect(await s.createForPlan('', [])).toBe(7);
      expect(api.ticketPark).toHaveBeenCalledExactlyOnceWith(WS, 7);
    });

    it('rejects when the ticket cannot be saved', async () => {
      api.ticketCreate.mockRejectedValue('disk full');
      const s = blank();
      await expect(s.createForPlan('an idea', [])).rejects.toThrow('disk full');
      expect(s.state()).toBe('failed');
      expect(s.id()).toBeNull();
    });

    it('a ticket that cannot be saved leaves the images in the box only', async () => {
      api.ticketCreate.mockRejectedValue('disk full');
      const s = blank();
      await expect(s.createForPlan('an idea', ['/a.png'])).rejects.toThrow('disk full');
      expect(s.screenshots()).toEqual([]);
      expect(s.text().description).toBe('');
    });
  });

  it('splitChips tells images from other paths', () => {
    expect(splitChips(['/a.png', '/r/x.ts', '/r/docs/'])).toEqual({ shots: ['/a.png'], paths: ['/r/x.ts', '/r/docs/'] });
    expect(splitChips(['1', '2', '3', '4', '5', '6'].map((n) => `/${n}.png`))).toMatchObject({ shots: ['/1.png', '/2.png', '/3.png', '/4.png', '/5.png'], paths: ['/6.png'] });
  });
});
