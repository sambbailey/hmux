import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { RemotesService, RemoteDto, RemoteStatus } from './remotes.service';
import { RemotesPanelComponent } from './remotes-panel.component';

const box: RemoteDto = { id: 'r1', name: 'Box', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777 };

function setup(list: RemoteDto[] = [box], status: Record<string, RemoteStatus> = { r1: { state: 'connected' } }) {
  const svc = {
    remotes: signal(list),
    status: signal(status),
    add: vi.fn(async () => box),
    update: vi.fn(async () => box),
    remove: vi.fn(async () => {}),
    test: vi.fn(async (): Promise<string | null> => null),
  };
  TestBed.configureTestingModule({ providers: [{ provide: RemotesService, useValue: svc }] });
  const f = TestBed.createComponent(RemotesPanelComponent);
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
    f.detectChanges();
  };
  const btn = (label: string) =>
    Array.from(el.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim() === label)!;
  const type = (label: string, value: string) => {
    const input = el.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!;
    input.value = value;
    input.dispatchEvent(new Event('input'));
  };
  return { f, el, svc, settle, btn, type };
}

describe('RemotesPanelComponent', () => {
  it('lists each remote with where it lives and how the link is', () => {
    const { el } = setup();
    expect(el.querySelector('.rname')!.textContent!.trim()).toBe('Box');
    expect(el.querySelector('.raddr')!.textContent!.trim()).toBe('sam@box.example.com · port 7777');
    expect(el.querySelector('.chip')!.textContent!.trim()).toBe('Connected');
    expect(el.querySelector('.chip')!.getAttribute('data-state')).toBe('connected');
  });

  it('says why a remote is offline', () => {
    const { el } = setup([box], { r1: { state: 'offline', error: 'daemon speaks protocol 2' } });
    expect(el.querySelector('.chip')!.textContent!.trim()).toBe('Offline');
    expect(el.querySelector('.rerr')!.textContent).toContain('daemon speaks protocol 2');
  });

  it('with no remotes it explains what one is', () => {
    const { el } = setup([], {});
    expect(el.querySelector('.empty')!.textContent).toContain('hmux-daemon serve');
  });

  it('adds a remote from the form, with the token, and closes it', async () => {
    const { el, svc, settle, btn, type } = setup([], {});
    btn('Add remote').click();
    await settle();
    expect(el.querySelector<HTMLInputElement>('input[aria-label="Port"]')!.value).toBe('7777');
    type('Name', 'Box');
    type('SSH host', 'box.example.com');
    type('SSH user', 'sam');
    type('Token', 'abc123');
    btn('Save').click();
    await settle();
    expect(svc.add).toHaveBeenCalledWith({ name: 'Box', sshHost: 'box.example.com', sshUser: 'sam', daemonPort: 7777 }, 'abc123');
    expect(el.querySelector('form')).toBeNull();
  });

  it('keeps the form open and shows the error when the backend refuses', async () => {
    const { el, svc, settle, btn, type } = setup([], {});
    svc.add.mockRejectedValueOnce('not a valid ssh host: "-x"');
    btn('Add remote').click();
    await settle();
    type('Name', 'Box');
    type('SSH host', '-x');
    type('Token', 't');
    btn('Save').click();
    await settle();
    expect(el.querySelector('.ferr')!.textContent).toContain('not a valid ssh host');
    expect(el.querySelector('form')).not.toBeNull();
  });

  it('will not send a form missing its name, host or (when adding) token', async () => {
    const { el, svc, settle, btn } = setup([], {});
    btn('Add remote').click();
    await settle();
    btn('Save').click();
    await settle();
    expect(svc.add).not.toHaveBeenCalled();
    expect(el.querySelector('.ferr')!.textContent).toContain('name');
  });

  it('edit keeps the stored token unless a new one is typed', async () => {
    const { el, svc, settle, btn, type } = setup();
    btn('Edit').click();
    await settle();
    expect(el.querySelector<HTMLInputElement>('input[aria-label="SSH host"]')!.value).toBe('box.example.com');
    expect(el.querySelector<HTMLInputElement>('input[aria-label="Token"]')!.placeholder).toContain('unchanged');
    type('SSH host', 'box2.example.com');
    btn('Save').click();
    await settle();
    expect(svc.update).toHaveBeenCalledWith('r1', { name: 'Box', sshHost: 'box2.example.com', sshUser: 'sam', daemonPort: 7777 }, undefined);
  });

  it('removes only after a second click', async () => {
    const { svc, settle, btn } = setup();
    btn('Remove').click();
    await settle();
    expect(svc.remove).not.toHaveBeenCalled();
    btn('Yes, remove').click();
    await settle();
    expect(svc.remove).toHaveBeenCalledWith('r1');
  });

  it('tests a connection and reports it', async () => {
    const { el, svc, settle, btn } = setup();
    btn('Test').click();
    await settle();
    expect(svc.test).toHaveBeenCalledWith('r1');
    expect(el.querySelector('.rtest')!.textContent).toContain('Works');
    svc.test.mockResolvedValueOnce('connection lost');
    btn('Test').click();
    await settle();
    expect(el.querySelector('.rtest')!.textContent).toContain('connection lost');
  });
});
