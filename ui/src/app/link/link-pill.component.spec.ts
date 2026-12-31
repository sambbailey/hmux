import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { WorkspaceDto } from '../api.service';
import { GitViewService } from '../git/git-view.service';
import { RemotesService } from '../remotes.service';
import { WorkspaceStore } from '../workspace-store';
import { LinkPillComponent } from './link-pill.component';
import { LastSeen, LinkService, LinkState } from './link.service';
import { MOCK_LINK, MOCK_LINK_TICKETS, MockLinkScene, mockLinkState } from './mock-link';
import { linkState } from './testing';

const local: WorkspaceDto = { id: 'w1', name: 'app', path: '/a', agents: [], groups: [], link: MOCK_LINK };

describe('LinkPillComponent', () => {
  const state = signal<LinkState | null>(null);
  const online = signal(true);
  const seen = signal<LastSeen | null>(null);
  const workspaces = signal<WorkspaceDto[]>([]);
  let links: Record<'bringIn' | 'undo' | 'push' | 'fix' | 'dismiss', ReturnType<typeof vi.fn>>;
  let connect: ReturnType<typeof vi.fn>;

  async function render(s: LinkState | null) {
    state.set(s);
    const f = TestBed.createComponent(LinkPillComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    await f.whenStable();
    const el = f.nativeElement as HTMLElement;
    const text = (sel: string) => el.querySelector(sel)?.textContent?.trim() ?? null;
    const buttons = () => [...el.querySelectorAll('.acts button')].map((b) => b.textContent!.trim());
    const click = async (label: string) => {
      ([...el.querySelectorAll('button')].find((b) => b.textContent!.trim() === label) as HTMLButtonElement).click();
      await f.whenStable();
    };
    const openCard = async () => {
      (el.querySelector('.pill') as HTMLButtonElement | null)?.click();
      await f.whenStable();
    };
    return { f, el, text, buttons, click, openCard };
  }

  beforeEach(() => {
    online.set(true);
    seen.set(null);
    workspaces.set([local]);
    links = { bringIn: vi.fn(async () => {}), undo: vi.fn(async () => {}), push: vi.fn(async () => {}), fix: vi.fn(async () => 49), dismiss: vi.fn(async () => {}) };
    connect = vi.fn(async () => {});
    TestBed.configureTestingModule({
      providers: [
        { provide: LinkService, useValue: { ...links, state: () => state, reread: async () => {}, online: () => online, lastSeen: () => seen } },
        { provide: RemotesService, useValue: { connect } },
        { provide: WorkspaceStore, useValue: { workspaces } },
        { provide: GitViewService, useValue: { compare: signal<string | null>(null) } },
      ],
    });
  });

  const rows: [MockLinkScene, string, string, string | null, string[]][] = [
    ['ready', '5 from devbox', 'devbox finished 5 tickets', 'Reviewed and merged there. Not on this Mac yet.', ['See changes', 'Bring in']],
    ['commits', '2 from devbox', 'devbox has 2 new commits', 'Reviewed and merged there. Not on this Mac yet.', ['See changes', 'Bring in']],
    ['rewritten', '5 from devbox', 'Commits you sent to devbox are gone from master', 'Bringing work in returns them.', ['See changes', 'Bring in anyway']],
    ['checking', 'Bringing in…', 'Running checks…', null, []],
    ['done', 'Brought in', '5 tickets are in your master', 'Nothing was pushed. Your master is 5 commits ahead of GitHub.', ['Undo', 'Push…']],
    ['clash', '2 files clash', '2 files need sorting out', 'Your master has not changed.', ['See changes', 'Let Claude fix it']],
    ['fixing', 'Fixing in T-49', 'T-49 is bringing devbox’s work in', 'Checks failed on the combined code. Claude is working on it. Your master has not changed.', ['Try again', 'Open T-49']],
    ['dirty', 'Not brought in', 'Commit or stash these first', null, ['Try again']],
    ['checks', 'Checks failed', 'Checks failed on the combined code', 'Your master has not changed.', ['Let Claude fix it']],
    ['pushfailed', 'Not pushed', 'The work is in your master, but not pushed', '! [rejected] master -> master (fetch first)', ['Try again']],
    ['failed', 'Not brought in', 'Not brought in', 'master kept moving; try again', ['Try again']],
  ];

  it.each(rows)('shows the %s card', async (scene, pill, title, text, buttons) => {
    const c = await render(mockLinkState(scene));
    expect(c.text('.pill')).toBe(pill);
    await c.openCard();
    expect(c.text('.title')).toBe(title);
    expect(c.text('.text')).toBe(text);
    expect(c.buttons()).toEqual(buttons);
  });

  it('lists the tickets and counts the other commits', async () => {
    const c = await render(mockLinkState('ready'));
    await c.openCard();
    expect(c.el.querySelectorAll('.list .li')).toHaveLength(MOCK_LINK_TICKETS.length);
    expect(c.text('.li')).toContain('T-41');
    expect(c.el.textContent).toContain('and 2 other commits');
  });

  it('counts one in the singular', async () => {
    const c = await render(linkState({ tip: 't', tickets: MOCK_LINK_TICKETS.slice(0, 1), otherCommits: 1 }));
    await c.openCard();
    expect(c.text('.title')).toBe('devbox finished 1 ticket');
    expect(c.el.textContent).toContain('and 1 other commit');
  });

  it('shows the files and the check output', async () => {
    const clash = await render(mockLinkState('clash'));
    await clash.openCard();
    expect(clash.el.textContent).toContain('src/parse/dates.ts');
    state.set(mockLinkState('checks'));
    await clash.f.whenStable();
    expect(clash.text('.output')).toContain('1 failed');
  });

  it('says offline only while work waits or tickets ran', async () => {
    online.set(false);
    seen.set({ at: Date.now() - 12 * 60_000, running: 3 });
    const c = await render(linkState());
    expect(c.text('.pill')).toBe('devbox offline');
    await c.openCard();
    expect(c.text('.title')).toBe('Can’t reach devbox');
    expect(c.text('.text')).toBe('It had 3 tickets running when last seen, 12 minutes ago. Its work stays there until it is back.');
    await c.click('Try again');
    expect(connect).toHaveBeenCalledWith('mock-devbox');
    seen.set({ at: 0, running: 0 });
    await c.f.whenStable();
    expect(c.text('.pill')).toBeNull();
  });

  it('has no pill when there is nothing to say', async () => {
    for (const s of [null, linkState(), mockLinkState('pushed')]) {
      expect((await render(s)).text('.pill')).toBeNull();
    }
    workspaces.set([{ ...local, link: undefined }]);
    expect((await render(mockLinkState('ready'))).text('.pill')).toBeNull();
    workspaces.set([{ ...local, connectionId: 'x' }]);
    expect((await render(mockLinkState('ready'))).text('.pill')).toBeNull();
  });

  it('asks before pushing', async () => {
    const c = await render({ ...mockLinkState('done'), aheadOfOrigin: 7 });
    await c.openCard();
    await c.click('Push…');
    expect(c.el.querySelector('hmx-confirm-dialog')!.textContent).toContain('Push master?');
    expect(c.el.textContent).toContain('This sends all 7 commits on your master that GitHub doesn\'t have, your own included.');
    expect(links.push).not.toHaveBeenCalled();
    await c.click('Cancel');
    expect(links.push).not.toHaveBeenCalled();
    await c.click('Push…');
    await c.click('Push');
    expect(links.push).toHaveBeenCalledWith('w1');
  });

  it('closes on Esc and an outside click, putting a finished Bring in away', async () => {
    const c = await render(mockLinkState('ready'));
    await c.openCard();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await c.f.whenStable();
    expect(c.el.querySelector('.card')).toBeNull();
    expect(links.dismiss).not.toHaveBeenCalled();
    state.set(mockLinkState('done'));
    await c.openCard();
    document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    await c.f.whenStable();
    expect(c.el.querySelector('.card')).toBeNull();
    expect(links.dismiss).toHaveBeenCalledWith('w1');
  });

  it('opens the Git view comparing, and the ticket that fixes a clash', async () => {
    const c = await render(mockLinkState('clash'));
    let opened = 0;
    let ticket = 0;
    c.f.componentInstance.openGit.subscribe(() => opened++);
    c.f.componentInstance.openTicket.subscribe((t) => (ticket = t));
    await c.openCard();
    await c.click('See changes');
    expect(opened).toBe(1);
    expect(TestBed.inject(GitViewService).compare()).toBe('w1');
    await c.openCard();
    await c.click('Let Claude fix it');
    expect(ticket).toBe(49);
  });

  it('opens the ticket that is already on it', async () => {
    const c = await render(mockLinkState('fixing'));
    let ticket = 0;
    c.f.componentInstance.openTicket.subscribe((t) => (ticket = t));
    await c.openCard();
    await c.click('Open T-49');
    expect(ticket).toBe(49);
    expect(links.fix).not.toHaveBeenCalled();
    expect(c.el.querySelector('.card')).toBeNull();
  });

  it('says so when the fix ticket needs the owner, and nothing once the work is in', async () => {
    const fixing = { id: 49, label: 'T-49', state: 'blocked' } as const;
    const c = await render(linkState({ otherCommits: 1, fixing }));
    await c.openCard();
    expect(c.text('.text')).toBe('It is blocked and needs you. Your master has not changed.');
    state.set(linkState({ otherCommits: 1, fixing: { ...fixing, state: 'backlog' } }));
    await c.f.whenStable();
    expect(c.text('.pill')).toBe('T-49 not started');
    expect(c.text('.title')).toBe('T-49 will bring devbox’s work in');
    expect(c.text('.text')).toBe('It has not started yet. Your master has not changed.');
    state.set(linkState({ fixing }));
    await c.f.whenStable();
    expect(c.text('.pill')).toBeNull();
  });

  it('names the machine whose files are in the way', async () => {
    const r = await render(linkState({ outcome: { kind: 'dirty', paths: ['a.ts'], on: 'devbox' } }));
    await r.openCard();
    expect(r.el.textContent).toContain('Commit or stash these on devbox first');
  });

  it('keeps the card inside a narrow window', async () => {
    const rect = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      return { left: this.classList.contains('card') ? -14 : 0 } as DOMRect;
    });
    const r = await render(mockLinkState('done'));
    await r.openCard();
    expect(r.el.querySelector<HTMLElement>('.card')!.style.right).toBe('-22px');
    rect.mockRestore();
  });

  it('spaces the added and removed counts', async () => {
    const r = await render(mockLinkState('ready'));
    await r.openCard();
    expect(r.el.querySelector('.stat')!.textContent).toBe('+212 −18');
  });
});
