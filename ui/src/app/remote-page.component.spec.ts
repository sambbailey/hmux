import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { RemotesService, RemoteDto, RemoteInput, RemoteStatus } from './remotes.service';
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
    update: vi.fn(async (id: string, input: RemoteInput) => {
      const r = { id, ...input };
      remotes.set([r]);
      return r;
    }),
    remove: vi.fn(async () => remotes.set([])),
    test: vi.fn(async (): Promise<string | null> => null),
  };
  TestBed.configureTestingModule({ providers: [{ provide: RemotesService, useValue: svc }] });
  const f = TestBed.createComponent(RemotePageComponent);
  f.componentRef.setInput('id', 'r1');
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
  return { f, el, svc, back, settle, radios, checked, note, btn };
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
    expect(s.svc.update).toHaveBeenCalledWith('r1', { name: 'Box', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777, claudeHere: true });
    expect(s.checked()).toBe('This Mac');
    expect(s.note()).toBe(HERE);
  });

  it('picking what is already picked saves nothing', async () => {
    const s = await setup();
    s.radios()[1].click();
    await s.settle();
    expect(s.svc.update).not.toHaveBeenCalled();
  });

  it('the arrow keys move the choice and focus', async () => {
    const s = await setup();
    document.body.appendChild(s.el);
    expect(s.radios().map((b) => b.tabIndex)).toEqual([-1, 0]);
    s.radios()[1].focus();
    s.radios()[1].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }));
    await s.settle();
    expect(s.checked()).toBe('This Mac');
    expect(document.activeElement).toBe(s.radios()[0]);
    expect(s.radios().map((b) => b.tabIndex)).toEqual([0, -1]);
    s.el.remove();
  });

  it('goes back and says why when saving fails', async () => {
    const s = await setup();
    s.svc.update.mockRejectedValueOnce('disk is <full>');
    s.btn('This Mac').click();
    await s.settle();
    expect(s.checked()).toBe('Box');
    expect(s.note()).toBe(THERE);
    expect(s.el.querySelector('[role="alert"]')!.textContent).toContain('disk is <full>');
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
});
