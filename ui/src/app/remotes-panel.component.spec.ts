import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { RemotesService, RemoteDto, RemoteStatus } from './remotes.service';
import { RemotesPanelComponent } from './remotes-panel.component';

const box: RemoteDto = { id: 'r1', name: 'Box', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777 };

type Dialog = { closed: { emit(id: string | null): void } };

async function setup(list: RemoteDto[] = [box], status: Record<string, RemoteStatus> = { r1: { state: 'connected' } }, opts: { hosts?: string[]; here?: boolean } = {}) {
  const svc = {
    remotes: signal(list),
    status: signal(status),
    supportsClaudeHere: signal<Record<string, boolean>>({}),
    claudeHere: vi.fn(() => !!opts.here),
    sshHosts: vi.fn(async () => opts.hosts ?? []),
    connect: vi.fn(async () => {}),
    add: vi.fn(async () => box),
    update: vi.fn(async () => box),
    remove: vi.fn(async () => {}),
    test: vi.fn(async (): Promise<string | null> => null),
  };
  TestBed.configureTestingModule({ providers: [{ provide: RemotesService, useValue: svc }] });
  const f = TestBed.createComponent(RemotesPanelComponent);
  const opened = vi.fn();
  f.componentInstance.open.subscribe(opened);
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
    f.detectChanges();
  };
  await settle();
  const rows = () => [...el.querySelectorAll<HTMLElement>('[data-remote]')];
  const text = (e: Element) => e.textContent!.replace(/\s+/g, ' ').trim();
  const stateOf = (i = 0) => text(rows()[i].querySelector('hmx-remote-state')!);
  const tone = (i = 0) => rows()[i].querySelector('hmx-remote-state .hmx-set-dot')?.getAttribute('data-tone');
  const button = (label: string) => el.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
  const address = () => el.querySelector<HTMLInputElement>('input[aria-label="Address"]')?.value;
  return { f, el, svc, settle, rows, text, stateOf, tone, button, address, opened };
}

describe('RemotesPanelComponent', () => {
  it('lists a connected remote with no button of its own', async () => {
    const s = await setup();
    expect(s.rows()[0].textContent).toContain('Box');
    expect(s.stateOf()).toBe('Connected');
    expect(s.tone()).toBe('ok');
    expect(s.rows()[0].querySelector('.hmx-gbtn')).toBeNull();
  });

  it('says when its Claude runs on this Mac', async () => {
    const s = await setup([box], undefined, { here: true });
    expect(s.stateOf()).toBe('Connected · Claude runs on this Mac');
  });

  it('spins while reconnecting', async () => {
    const s = await setup([box], {});
    expect(s.stateOf()).toBe('Reconnecting…');
    expect(s.rows()[0].querySelector('.hmx-spin')).not.toBeNull();
  });

  it('offers Try again when it cannot be reached', async () => {
    const s = await setup([box], { r1: { state: 'offline', error: 'could not open the SSH tunnel to box.example.com: check that `ssh box.example.com` works without a prompt' } });
    expect(s.stateOf()).toBe('Offline. Could not reach it over SSH');
    expect(s.tone()).toBe('err');
    s.button('Try again Box')!.click();
    expect(s.svc.connect).toHaveBeenCalledWith('r1');
    expect(s.opened).not.toHaveBeenCalled();
  });

  it('shows any other reason as it came, as text', async () => {
    const s = await setup([box], { r1: { state: 'offline', error: 'daemon speaks <b>protocol</b> 2' } });
    expect(s.stateOf()).toBe('Offline. daemon speaks <b>protocol</b> 2');
    expect(s.rows()[0].querySelector('b')).toBeNull();
  });

  it('offers Edit for a wrong token', async () => {
    const s = await setup([box], { r1: { state: 'offline', error: 'wrong token' } });
    expect(s.stateOf()).toBe('Wrong token');
    expect(s.tone()).toBe('warn');
    s.button('Edit Box')!.click();
    await s.settle();
    expect(s.address()).toBe('sam@box.example.com');
  });

  it('a row opens its page', async () => {
    const s = await setup();
    s.button('Box settings')!.click();
    expect(s.opened).toHaveBeenCalledWith('r1');
  });

  it('lists ssh config hosts not added yet, then Another machine', async () => {
    const s = await setup([box], undefined, { hosts: ['box.example.com', 'nas', '<i>lab</i>'] });
    expect([...s.el.querySelectorAll('.available .name')].map(s.text)).toEqual(['nas', '<i>lab</i>', 'Another machine']);
    expect(s.el.querySelector('.available i')).toBeNull();
  });

  it('Add on a host opens the dialog with its address', async () => {
    const s = await setup([], {}, { hosts: ['nas'] });
    s.button('Add nas')!.click();
    await s.settle();
    expect(s.el.querySelector('hmx-remote-connect-dialog')!.textContent).toContain('Add a remote');
    expect(s.address()).toBe('nas');
  });

  it('Another machine opens an empty dialog', async () => {
    const s = await setup([], {});
    s.button('Add another machine')!.click();
    await s.settle();
    expect(s.address()).toBe('');
  });

  it('with no remotes it explains what one is', async () => {
    const s = await setup([], {});
    expect(s.el.querySelector('.empty')!.textContent).toContain('hmux-daemon serve');
  });

  describe('when the dialog closes and the button that opened it is gone', () => {
    async function openWith(s: Awaited<ReturnType<typeof setup>>, label: string) {
      document.body.appendChild(s.el);
      s.button(label)!.focus();
      s.button(label)!.click();
      await s.settle();
      return s.f.debugElement.query((d) => d.name === 'hmx-remote-connect-dialog').componentInstance as Dialog;
    }
    afterEach(() => (document.activeElement as HTMLElement | null)?.blur());

    it('focus goes to the row of the remote that was edited', async () => {
      const s = await setup([box], { r1: { state: 'offline', error: 'wrong token' } });
      const d = await openWith(s, 'Edit Box');
      s.svc.status.set({ r1: { state: 'connected' } });
      await s.settle();
      d.closed.emit('r1');
      await s.settle();
      expect(document.activeElement).toBe(s.button('Box settings'));
      s.el.remove();
    });

    it('focus goes to the row of the remote that was added', async () => {
      const s = await setup([], {}, { hosts: ['nas'] });
      const d = await openWith(s, 'Add nas');
      s.svc.remotes.set([{ ...box, id: 'r2', name: 'NAS', sshHost: 'nas' }]);
      await s.settle();
      d.closed.emit('r2');
      await s.settle();
      expect(document.activeElement).toBe(s.button('NAS settings'));
      s.el.remove();
    });

    it('focus goes back to the host when adding it was given up', async () => {
      const s = await setup([], {}, { hosts: ['nas'] });
      const d = await openWith(s, 'Add nas');
      s.svc.remotes.set([{ ...box, id: 'r2', sshHost: 'nas' }]);
      await s.settle();
      s.svc.remotes.set([]);
      d.closed.emit(null);
      await s.settle();
      expect(document.activeElement).toBe(s.button('Add nas'));
      s.el.remove();
    });
  });
});
