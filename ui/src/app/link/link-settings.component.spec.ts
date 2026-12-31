import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, WorkspaceDto } from '../api.service';
import type { RemoteDto } from '../remotes.service';
import { RemotesService } from '../remotes.service';
import type { RemoteStatus } from '../remotes.service';
import { WorkspaceStore } from '../workspace-store';
import { LinkSettingsComponent } from './link-settings.component';
import { LinkService, LinkState } from './link.service';
import { MOCK_LINK } from './mock-link';
import { linkState } from './testing';

const local: WorkspaceDto = { id: 'w1', name: 'tallycsv', path: '/a/tallycsv', agents: [], groups: [], isRepo: true };
const theirs: WorkspaceDto = { id: 'r1', name: 'tallycsv', path: '/home/s/code/tallycsv', agents: [], groups: [], isRepo: true, connectionId: 'd' };
const devbox = { id: 'd', name: 'devbox', sshHost: 'devbox', sshUser: null } as unknown as RemoteDto;

describe('LinkSettingsComponent', () => {
  const workspaces = signal<WorkspaceDto[]>([]);
  const remotes = signal<RemoteDto[]>([]);
  const status = signal<Record<string, RemoteStatus>>({});
  const state = signal<LinkState | null>(null);
  let links: Record<'link' | 'unlink' | 'options' | 'candidates', ReturnType<typeof vi.fn>>;
  let createWorkspace: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    workspaces.set([local, theirs]);
    remotes.set([devbox]);
    status.set({ d: { state: 'connected' } as RemoteStatus });
    state.set(null);
    links = {
      link: vi.fn(async () => {}),
      unlink: vi.fn(async () => {}),
      options: vi.fn(async () => {}),
      candidates: vi.fn(async () => [theirs]),
    };
    createWorkspace = vi.fn(async () => ({ ...theirs, id: 'r2' }));
    TestBed.configureTestingModule({
      providers: [
        { provide: LinkService, useValue: { ...links, state: () => state } },
        { provide: RemotesService, useValue: { remotes, status } },
        { provide: WorkspaceStore, useValue: { workspaces } },
        { provide: HmuxApi, useValue: { createWorkspace, fsList: async () => ({ path: '/srv', parent: '/', entries: [], isRepo: false }) } },
      ],
    });
  });

  async function render(id = 'w1') {
    const f = TestBed.createComponent(LinkSettingsComponent);
    f.componentRef.setInput('workspaceId', id);
    document.body.appendChild(f.nativeElement);
    const settle = async () => {
      await f.whenStable();
      await new Promise((r) => setTimeout(r));
      f.detectChanges();
    };
    await settle();
    const el = f.nativeElement as HTMLElement;
    const click = async (label: string) => {
      ([...el.querySelectorAll('button')].find((b) => b.textContent!.trim() === label) as HTMLButtonElement).click();
      await settle();
    };
    const switches = () => [...el.querySelectorAll('[role="switch"]')] as HTMLButtonElement[];
    return { f, el, click, switches, settle };
  }

  it('links the chosen remote workspace', async () => {
    const { el, click } = await render();
    expect(el.textContent).toContain('Also runs on');
    await click('Link');
    expect(links.link).toHaveBeenCalledWith('w1', 'd', 'r1');
  });

  it('a new link has both switches off', async () => {
    workspaces.set([{ ...local, link: { ...MOCK_LINK, remoteName: 'devbox', autoBringIn: false, pushAfter: false } }, theirs]);
    const { el, switches } = await render();
    expect(el.textContent).toContain('on devbox');
    expect(switches().map((s) => s.getAttribute('aria-checked'))).toEqual(['false', 'false']);
    expect(el.textContent).toContain('Sends everything on your master, your own unpushed commits too.');
    switches()[0].click();
    expect(links.options).toHaveBeenLastCalledWith('w1', { autoBringIn: true });
  });

  it('a failed link shows why under the row', async () => {
    links.link.mockRejectedValue('These two folders share no history.');
    const { el, click } = await render();
    await click('Link');
    expect(el.querySelector('[role="alert"]')?.textContent).toContain('These two folders share no history.');
    expect(el.textContent).not.toContain('Unlink');
  });

  it('a linked workspace with something left to do says it under the row', async () => {
    links.link.mockResolvedValue('Linked. Git on devbox has no user.name.');
    const { el, click } = await render();
    await click('Link');
    expect(el.querySelector('[role="alert"]')?.textContent).toContain('Linked. Git on devbox has no user.name.');
  });

  it('shows nothing for a remote workspace or a plain folder', async () => {
    expect((await render('r1')).el.textContent?.trim()).toBe('');
    workspaces.set([{ ...local, isRepo: false }]);
    expect((await render()).el.textContent?.trim()).toBe('');
  });

  it('asks for a remote when there is none', async () => {
    remotes.set([]);
    const { el } = await render();
    expect(el.textContent).toContain('Add a remote in Settings › Remotes first.');
  });

  it('picks a folder and adds it on the remote', async () => {
    links.candidates.mockResolvedValue([]);
    const r = await render();
    await r.click('Pick a folder…');
    const picker = r.f.debugElement.query((d) => d.name === 'hmx-remote-folder-dialog');
    picker.triggerEventHandler('chosen', '/srv/other');
    await r.settle();
    expect(createWorkspace).toHaveBeenCalledWith('', '/srv/other', 'd');
    await r.click('Link');
    expect(links.link).toHaveBeenCalledWith('w1', 'd', 'r2');
  });

  it('unlink confirms with the waiting count', async () => {
    workspaces.set([{ ...local, link: { ...MOCK_LINK, remoteName: 'devbox' } }]);
    state.set(linkState({ tickets: [1, 2, 3, 4, 5].map((id) => ({ id, label: `T-${id}`, title: 't', mergeSha: 'a', additions: 0, deletions: 0 })) }));
    const { el, click } = await render();
    await click('Unlink');
    const text = el.querySelector('hmx-confirm-dialog')!.textContent!;
    expect(text).toContain('Unlink devbox?');
    expect(text).toContain('You get two workspaces again. Nothing is deleted.');
    expect(text).toContain('5 tickets have not been brought in.');
    expect(links.unlink).not.toHaveBeenCalled();
    ([...el.querySelectorAll('hmx-confirm-dialog button')].at(-1) as HTMLButtonElement).click();
    expect(links.unlink).toHaveBeenCalledWith('w1');
  });
});
