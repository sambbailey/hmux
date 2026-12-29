import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { RemotesService, RemoteDto } from './remotes.service';
import { RemoteConnectDialogComponent, formatAddress, parseAddress } from './remote-connect-dialog.component';

const box: RemoteDto = { id: 'r1', name: 'Box', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777 };

describe('parseAddress', () => {
  it('reads user, host and port, defaulting the port', () => {
    expect(parseAddress('sam@box.lan:9000')).toEqual({ user: 'sam', host: 'box.lan', port: 9000 });
    expect(parseAddress(' box ')).toEqual({ host: 'box', port: 7777 });
    expect(parseAddress('box:22')).toEqual({ host: 'box', port: 22 });
  });

  it('refuses what is not an address', () => {
    expect(parseAddress('')).toBeNull();
    expect(parseAddress('a b')).toBeNull();
    expect(parseAddress('box:99999')).toBeNull();
    expect(parseAddress('a@b@c')).toBeNull();
  });

  it('formats back, leaving out the default port', () => {
    expect(formatAddress(box)).toBe('sam@box.example.com');
    expect(formatAddress({ sshHost: 'h', daemonPort: 9000 })).toBe('h:9000');
  });
});

function setup(remote: RemoteDto | null = null, saved: () => Promise<RemoteDto | undefined> = async () => remote ?? undefined) {
  const svc = {
    saved: vi.fn(saved),
    remotes: signal<RemoteDto[]>([]),
    status: signal({}),
    supportsClaudeHere: signal<Record<string, boolean>>({}),
    add: vi.fn(async () => box),
    update: vi.fn(async () => box),
    remove: vi.fn(async () => {}),
    setClaudeHere: vi.fn(async () => {}),
    test: vi.fn(async (_id: string, onTunnel?: () => void): Promise<string | null> => {
      onTunnel?.();
      return null;
    }),
  };
  TestBed.configureTestingModule({ providers: [{ provide: RemotesService, useValue: svc }] });
  const f = TestBed.createComponent(RemoteConnectDialogComponent);
  f.componentRef.setInput('remote', remote);
  const closed = vi.fn();
  f.componentInstance.closed.subscribe(closed);
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await new Promise((r) => setTimeout(r));
    await f.whenStable();
    f.detectChanges();
  };
  const btn = (label: string) =>
    Array.from(el.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim() === label)!;
  const type = (label: string, value: string) => {
    const input = el.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!;
    input.value = value;
    input.dispatchEvent(new Event('input'));
    f.detectChanges();
  };
  const submit = async () => {
    el.querySelector('form')!.dispatchEvent(new Event('submit'));
    await settle();
  };
  return { f, el, svc, settle, btn, type, submit, closed };
}

describe('RemoteConnectDialogComponent', () => {
  it('splits the address as you type', () => {
    const { el, type } = setup();
    type('Address', 'sam@box.lan:9000');
    expect(el.querySelector('.hint')!.textContent!.replace(/\s+/g, ' ')).toContain('user sam · host box.lan · port 9000');
  });

  it('adds, checks tunnel then daemon, and ends on Done', async () => {
    const { el, svc, type, submit, btn, closed } = setup();
    type('Address', 'sam@box.example.com');
    type('Token', 'abc123');
    await submit();
    expect(svc.add).toHaveBeenCalledWith({ name: 'box.example.com', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777, claudeHere: true }, 'abc123');
    expect(svc.test).toHaveBeenCalledWith('r1', expect.any(Function));
    const states = [...el.querySelectorAll('.checks li')].map((l) => l.getAttribute('data-state'));
    expect(states).toEqual(['ok', 'ok']);
    btn('Done').click();
    expect(closed).toHaveBeenCalled();
    expect(svc.remove).not.toHaveBeenCalled();
  });

  it('marks the failing step, offers Try again, and updates rather than re-adds', async () => {
    const { el, svc, type, submit, btn } = setup();
    svc.test.mockImplementationOnce(async () => 'ssh: connection refused');
    type('Address', 'box');
    type('Token', 't');
    type('Name', 'Build box');
    await submit();
    expect([...el.querySelectorAll('.checks li')].map((l) => l.getAttribute('data-state'))).toEqual(['bad', 'wait']);
    expect(el.querySelector('.err')!.textContent).toContain('connection refused');
    expect(btn('Try again')).toBeTruthy();
    await submit();
    expect(svc.add).toHaveBeenCalledTimes(1);
    expect(svc.update).toHaveBeenCalledWith('r1', { name: 'Build box', sshHost: 'box', daemonPort: 7777, claudeHere: true }, 't');
  });

  it('a new remote that never connected is forgotten on Cancel', async () => {
    const { svc, type, submit, btn, closed, settle } = setup();
    svc.test.mockImplementationOnce(async () => 'refused');
    type('Address', 'box');
    type('Token', 't');
    await submit();
    btn('Cancel').click();
    await settle();
    expect(svc.remove).toHaveBeenCalledWith('r1');
    expect(closed).toHaveBeenCalled();
  });

  it('will not send without an address or, when adding, a token', async () => {
    const { el, svc, type, submit } = setup();
    await submit();
    expect(el.querySelector('.err')!.textContent).toContain('address');
    type('Address', 'box');
    await submit();
    expect(el.querySelector('.err')!.textContent).toContain('token');
    expect(svc.add).not.toHaveBeenCalled();
  });

  it('shows a backend refusal and stays on the form', async () => {
    const { el, svc, type, submit } = setup();
    svc.add.mockRejectedValueOnce('not a valid ssh host: "-x"');
    type('Address', 'box');
    type('Token', 't');
    await submit();
    expect(el.querySelector('.err')!.textContent).toContain('not a valid ssh host');
    expect(el.querySelector('.checks')).toBeNull();
  });

  it('edit keeps the stored token unless a new one is typed', async () => {
    const { el, svc, submit } = setup(box);
    expect(el.querySelector<HTMLInputElement>('input[aria-label="Token"]')!.placeholder).toBe('unchanged');
    await submit();
    expect(svc.update).toHaveBeenCalledWith('r1', { name: 'Box', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777 }, undefined);
  });

  const picked = (el: HTMLElement) => el.querySelector('[role="radio"][aria-checked="true"]')!.textContent!.trim();

  it('adding starts Claude on this Mac and can put it on the remote', async () => {
    const { el, svc, type, submit, btn, f } = setup();
    expect(el.querySelector('h2')!.textContent).toBe('Add a remote');
    expect(picked(el)).toBe('This Mac');
    expect(btn('The remote')).toBeTruthy();
    type('Address', 'sam@box.lan');
    type('Token', 't');
    btn('box.lan').click();
    f.detectChanges();
    expect(el.textContent).toContain('Uses the Claude account signed in on box.lan. Agents keep running without this Mac.');
    await submit();
    expect(svc.add).toHaveBeenCalledWith(expect.objectContaining({ claudeHere: false }), 't');
  });

  it('editing shows the saved value and leaves it alone', async () => {
    const { el, svc, type, submit } = setup({ ...box, claudeHere: true });
    expect(picked(el)).toBe('This Mac');
    type('Name', 'Other');
    await submit();
    expect(svc.update.mock.calls[0]).toEqual(['r1', { name: 'Other', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777 }, undefined]);
  });

  it('editing one on the remote starts there and saves a change', async () => {
    const { el, svc, submit, btn, f } = setup(box);
    expect(picked(el)).toBe('Box');
    btn('This Mac').click();
    f.detectChanges();
    await submit();
    expect(svc.update).toHaveBeenCalledWith('r1', expect.objectContaining({ claudeHere: true }), undefined);
  });

  it('editing an old remote cannot put Claude on this Mac', () => {
    const { el, svc, f } = setup(box);
    svc.supportsClaudeHere.set({ r1: false });
    f.detectChanges();
    expect([...el.querySelectorAll<HTMLButtonElement>('[role="radio"]')].every((b) => b.disabled)).toBe(true);
    expect(el.textContent).toContain('Update hmux on Box to run Claude on this Mac.');
  });

  it('a new remote that turns out too old shows and saves the remote', async () => {
    const { el, svc, type, submit, settle, btn, closed } = setup();
    type('Address', 'sam@box.example.com');
    type('Token', 't');
    await submit();
    expect(svc.add).toHaveBeenCalledWith(expect.objectContaining({ claudeHere: true }), 't');
    expect(svc.setClaudeHere).not.toHaveBeenCalled();
    svc.supportsClaudeHere.set({ r1: false });
    await settle();
    expect(picked(el)).toBe('box.example.com');
    expect([...el.querySelectorAll<HTMLButtonElement>('[role="radio"]')].every((b) => b.disabled)).toBe(true);
    expect(el.textContent).toContain('Update hmux on box.example.com to run Claude on this Mac.');
    expect(svc.setClaudeHere).toHaveBeenCalledTimes(1);
    expect(svc.setClaudeHere).toHaveBeenCalledWith('r1', false);
    btn('Done').click();
    expect(closed).toHaveBeenCalledWith('r1');
  });

  it('trying again on one that is too old saves what is shown', async () => {
    const { el, svc, type, submit, settle } = setup();
    svc.test.mockResolvedValueOnce("Box didn't answer within 10 seconds");
    type('Address', 'box');
    type('Token', 't');
    await submit();
    svc.supportsClaudeHere.set({ r1: false });
    await settle();
    // A new link asks again: until it answers nothing is known.
    svc.update.mockImplementationOnce(async () => (svc.supportsClaudeHere.set({}), box));
    await submit();
    expect(svc.update).toHaveBeenCalledWith('r1', expect.objectContaining({ claudeHere: false }), 't');
    expect(picked(el)).toBe('box');
  });

  it('a pick in an edit is put back when the remote turns out too old', async () => {
    const { el, svc, submit, settle, btn, f } = setup(box);
    btn('This Mac').click();
    f.detectChanges();
    await submit();
    svc.supportsClaudeHere.set({ r1: false });
    await settle();
    expect(picked(el)).toBe('Box');
    expect(svc.setClaudeHere).toHaveBeenCalledWith('r1', false);
  });

  it('says so when that cannot be saved', async () => {
    const { el, svc, type, submit, settle } = setup();
    svc.setClaudeHere.mockRejectedValueOnce('disk is full');
    type('Address', 'box');
    type('Token', 't');
    await submit();
    svc.supportsClaudeHere.set({ r1: false });
    await settle();
    expect(el.querySelector('.err')!.textContent).toContain('disk is full');
    expect(svc.setClaudeHere).toHaveBeenCalledTimes(1);
  });
});

/** This window's list loads at startup: another may have changed the remote since. */
describe('RemoteConnectDialogComponent: editing from a stale list', () => {
  const current: RemoteDto = { ...box, name: 'Renamed', sshHost: 'new.example.com', daemonPort: 9000, claudeHere: true };
  const value = (el: HTMLElement, label: string) => el.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!.value;

  it('shows and saves the record as it is now', async () => {
    const t = setup(box, async () => current);
    await t.settle();
    expect(t.svc.saved).toHaveBeenCalledWith('r1');
    expect(value(t.el, 'Address')).toBe('sam@new.example.com:9000');
    expect(value(t.el, 'Name')).toBe('Renamed');
    expect(t.el.querySelector('h2')!.textContent).toBe('Edit Renamed');
    expect(t.el.querySelector('[role="radio"][aria-checked="true"]')!.textContent!.trim()).toBe('This Mac');
    await t.submit();
    expect(t.svc.update).toHaveBeenCalledWith('r1', { name: 'Renamed', sshHost: 'new.example.com', sshUser: 'sam', daemonPort: 9000 }, undefined);
  });

  it('keeps what was typed while it was read, and waits for it before saving', async () => {
    let answer!: (r: RemoteDto) => void;
    const t = setup(box, () => new Promise((resolve) => (answer = resolve)));
    t.type('Name', 'Mine');
    await t.submit();
    expect(t.svc.update).not.toHaveBeenCalled();
    answer(current);
    await t.settle();
    expect(value(t.el, 'Name')).toBe('Mine');
    expect(t.svc.update).toHaveBeenCalledWith('r1', { name: 'Mine', sshHost: 'new.example.com', sshUser: 'sam', daemonPort: 9000 }, undefined);
  });

  it('says a removed remote is gone and saves nothing', async () => {
    const t = setup(box, async () => undefined);
    await t.settle();
    const gone = 'This remote was removed from hmux in another window.';
    expect(t.el.querySelector('.err')!.textContent).toBe(gone);
    await t.submit();
    expect(t.svc.update).not.toHaveBeenCalled();
    expect(t.el.querySelector('.err')!.textContent).toBe(gone);
  });

  it('does not save over a record it could not read, and reads again', async () => {
    let fails = true;
    const t = setup(box, async () => {
      if (fails) throw 'no app';
      return current;
    });
    await t.settle();
    await t.submit();
    expect(t.svc.update).not.toHaveBeenCalled();
    expect(t.el.querySelector('.err')!.textContent).toContain('no app');
    fails = false;
    await t.submit();
    expect(t.svc.update).toHaveBeenCalledWith('r1', expect.objectContaining({ name: 'Renamed' }), undefined);
  });
});
