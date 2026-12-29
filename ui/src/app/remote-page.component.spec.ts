import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { RemotesService, RemoteDto, RemoteStatus } from './remotes.service';
import { RemotePageComponent } from './remote-page.component';

const box: RemoteDto = { id: 'r1', name: 'Box', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777 };
const HERE = 'Uses this Mac’s Claude account. Files, commands and builds stay on Box. Agents stop if this Mac sleeps, disconnects or quits hmux.';
const THERE = 'Uses the Claude account signed in on Box. Agents keep running without this Mac.';

async function setup(remote: RemoteDto = box, supports: Record<string, boolean> = { r1: true }, status: RemoteStatus = { state: 'connected' }) {
  const remotes = signal([remote]);
  const svc = {
    remotes,
    status: signal<Record<string, RemoteStatus>>({ r1: status }),
    supportsClaudeHere: signal(supports),
    claudeHere: vi.fn(() => supports['r1'] === true && !!remotes()[0]?.claudeHere),
    connect: vi.fn(async () => {}),
    update: vi.fn(async () => remotes()[0]),
    setClaudeHere: vi.fn(async (_id: string, claudeHere: boolean) => remotes.update((l) => l.map((r) => ({ ...r, claudeHere })))),
    remove: vi.fn(async () => remotes.set([])),
    test: vi.fn(async (): Promise<string | null> => null),
  };
  TestBed.configureTestingModule({ providers: [{ provide: RemotesService, useValue: svc }] });
  const f = TestBed.createComponent(RemotePageComponent);
  f.componentRef.setInput('id', 'r1');
  const late = vi.fn();
  f.componentRef.setInput('failedLate', late);
  const back = vi.fn();
  f.componentInstance.back.subscribe(back);
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await new Promise((r) => setTimeout(r));
    await f.whenStable();
    f.detectChanges();
  };
  await settle();
  const radios = () => [...el.querySelectorAll<HTMLButtonElement>('[role="radio"]')];
  const checked = () => radios().find((b) => b.getAttribute('aria-checked') === 'true')!.textContent!.trim();
  const note = () => el.querySelector('.run-note')!.textContent!.trim();
  const btn = (label: string, root: ParentNode = el) => [...root.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent!.trim() === label)!;
  return { f, el, svc, back, late, settle, radios, checked, note, btn };
}

describe('RemotePageComponent', () => {
  it('heads the page with the name, state and address', async () => {
    const s = await setup({ ...box, daemonPort: 9000 });
    expect(s.el.querySelector('h2')!.textContent).toBe('Box');
    expect(s.el.querySelector('hmx-remote-state')!.textContent!.trim()).toBe('Connected');
    expect(s.el.textContent).toContain('sam@box.example.com:9000');
    expect(s.el.textContent).toContain('For new Claude tabs. Claude Code, Codex, Grok Build and terminals always run on Box.');
    s.btn('Remotes').click();
    expect(s.back).toHaveBeenCalled();
  });

  it('keeps a remote on itself until changed; choosing This Mac saves and the note follows', async () => {
    const s = await setup();
    expect(s.radios().map((b) => b.textContent!.trim())).toEqual(['This Mac', 'Box']);
    expect(s.checked()).toBe('Box');
    expect(s.note()).toBe(THERE);
    s.btn('This Mac').click();
    await s.settle();
    expect(s.svc.setClaudeHere).toHaveBeenCalledWith('r1', true);
    expect(s.svc.update).not.toHaveBeenCalled();
    expect(s.checked()).toBe('This Mac');
    expect(s.note()).toBe(HERE);
  });

  it('picking what is already picked saves nothing', async () => {
    const s = await setup();
    s.radios()[1].click();
    await s.settle();
    expect(s.svc.setClaudeHere).not.toHaveBeenCalled();
  });

  it('the arrow keys only move focus; the focused choice is saved when pressed', async () => {
    const s = await setup();
    document.body.appendChild(s.el);
    const tabs = () => s.radios().map((b) => b.tabIndex);
    const press = async (key: string) => {
      document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
      await s.settle();
    };
    expect(tabs()).toEqual([-1, 0]);
    s.radios()[1].focus();
    for (const key of ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'ArrowLeft']) await press(key);
    expect(document.activeElement).toBe(s.radios()[0]);
    expect(tabs()).toEqual([0, -1]);
    expect(s.checked()).toBe('Box');
    expect(s.svc.setClaudeHere).not.toHaveBeenCalled();
    // Space and Enter on a button click it.
    s.radios()[0].click();
    await s.settle();
    expect(s.svc.setClaudeHere).toHaveBeenCalledTimes(1);
    expect(s.checked()).toBe('This Mac');
    // Left without picking, Tab comes back to what is picked.
    await press('ArrowRight');
    s.btn('Test').focus();
    await s.settle();
    expect(tabs()).toEqual([0, -1]);
    s.el.remove();
  });

  it('takes no other choice while one is being saved, and keeps focus', async () => {
    const s = await setup();
    document.body.appendChild(s.el);
    let saved!: () => void;
    s.svc.setClaudeHere.mockImplementationOnce(() => new Promise<void>((r) => (saved = r)));
    s.radios()[0].focus();
    s.radios()[0].click();
    await s.settle();
    expect(s.radios().map((b) => b.getAttribute('aria-disabled'))).toEqual(['true', 'true']);
    expect(document.activeElement).toBe(s.radios()[0]);
    s.radios()[1].click();
    await s.settle();
    expect(s.svc.setClaudeHere).toHaveBeenCalledTimes(1);
    saved();
    await s.settle();
    expect(s.radios()[0].getAttribute('aria-disabled')).toBeNull();
    s.el.remove();
  });

  it('a save that fails after the page is left is handed on, naming the remote', async () => {
    const s = await setup();
    let fail!: (e: unknown) => void;
    s.svc.setClaudeHere.mockImplementationOnce(() => new Promise<void>((_, no) => (fail = no)));
    s.btn('This Mac').click();
    await s.settle();
    s.f.destroy();
    fail('disk is full');
    await new Promise((r) => setTimeout(r));
    expect(s.late).toHaveBeenCalledWith('Box: disk is full');
  });

  it('shows the whole reason it is offline, as text', async () => {
    const why = 'could not open the SSH tunnel to box.example.com: check that `ssh <box>` works without a prompt';
    const s = await setup(box, {}, { state: 'offline', error: why });
    expect(s.el.querySelector('hmx-remote-state')!.textContent!.trim()).toBe('Offline. Could not reach it over SSH');
    expect(s.el.querySelector('.why')!.textContent!.trim()).toBe(why);
    s.svc.status.set({ r1: { state: 'offline', error: 'wrong token' } });
    await s.settle();
    expect(s.el.querySelector('.why')).toBeNull();
  });

  it('goes back and says why when saving fails', async () => {
    const s = await setup();
    s.svc.setClaudeHere.mockRejectedValueOnce('disk is <full>');
    s.btn('This Mac').click();
    await s.settle();
    expect(s.checked()).toBe('Box');
    expect(s.note()).toBe(THERE);
    expect(s.el.querySelector('[role="alert"]')!.textContent).toContain('disk is <full>');
    expect(s.late).not.toHaveBeenCalled();
  });

  it('is off for an old remote, saying to update it', async () => {
    const s = await setup({ ...box, claudeHere: true }, { r1: false });
    expect(s.radios().every((b) => b.disabled)).toBe(true);
    expect(s.checked()).toBe('Box');
    expect(s.note()).toBe('Update hmux on Box to run Claude on this Mac.');
  });

  it('shows the saved value, open to change, while the remote has not said', async () => {
    const s = await setup({ ...box, claudeHere: true }, {}, { state: 'reconnecting' });
    expect(s.checked()).toBe('This Mac');
    expect(s.radios().some((b) => b.disabled)).toBe(false);
    expect(s.note()).toBe(HERE);
  });

  it('Test reports the answer', async () => {
    const s = await setup();
    expect(s.el.textContent).toContain('Checks SSH and that hmux answers on Box.');
    s.btn('Test').click();
    await s.settle();
    expect(s.svc.test).toHaveBeenCalledWith('r1');
    expect(s.el.textContent).toContain('Works: the daemon answered.');
    s.svc.test.mockResolvedValueOnce('connection lost');
    s.btn('Test').click();
    await s.settle();
    expect(s.el.textContent).toContain('connection lost');
  });

  it('Edit opens the dialog filled from the remote', async () => {
    const s = await setup();
    s.btn('Edit').click();
    await s.settle();
    expect(s.el.querySelector<HTMLInputElement>('input[aria-label="Name"]')!.value).toBe('Box');
  });

  it('Remove asks first, then goes back', async () => {
    const s = await setup();
    s.btn('Remove').click();
    await s.settle();
    expect(s.svc.remove).not.toHaveBeenCalled();
    const ask = s.el.querySelector('hmx-confirm-dialog')!;
    expect(ask.textContent).toContain('Remove Box?');
    s.btn('Remove', ask).click();
    await s.settle();
    expect(s.svc.remove).toHaveBeenCalledWith('r1');
    expect(s.back).toHaveBeenCalledTimes(1);
  });

  it('says why when it cannot be removed', async () => {
    const s = await setup();
    s.svc.remove.mockRejectedValueOnce('keychain locked');
    s.btn('Remove').click();
    await s.settle();
    s.btn('Remove', s.el.querySelector('hmx-confirm-dialog')!).click();
    await s.settle();
    expect(s.el.querySelector('[role="alert"]')!.textContent).toContain('keychain locked');
    expect(s.back).not.toHaveBeenCalled();
  });

  it('drops a test answer once the remote is edited', async () => {
    const s = await setup();
    s.btn('Test').click();
    await s.settle();
    s.btn('Edit').click();
    await s.settle();
    s.btn('Cancel').click();
    await s.settle();
    expect(s.el.textContent).toContain('Checks SSH and that hmux answers on Box.');
  });

  it('a test under way says nothing once the remote is edited', async () => {
    const s = await setup();
    let answer!: (e: string | null) => void;
    s.svc.test.mockImplementationOnce(() => new Promise((r) => (answer = r)));
    s.btn('Test').click();
    await s.settle();
    s.btn('Edit').click();
    await s.settle();
    s.btn('Cancel').click();
    await s.settle();
    answer('the old address is gone');
    await s.settle();
    expect(s.el.textContent).toContain('Checks SSH and that hmux answers on Box.');
    expect(s.el.textContent).not.toContain('the old address is gone');
    s.btn('Test').click();
    await s.settle();
    expect(s.el.textContent).toContain('Works: the daemon answered.');
  });

  it('nor when its address changed some other way', async () => {
    const s = await setup();
    let answer!: (e: string | null) => void;
    s.svc.test.mockImplementationOnce(() => new Promise((r) => (answer = r)));
    s.btn('Test').click();
    await s.settle();
    s.svc.remotes.set([{ ...box, sshHost: 'elsewhere.example.com' }]);
    answer(null);
    await s.settle();
    expect(s.el.textContent).toContain('Checks SSH and that hmux answers on Box.');
  });
});
