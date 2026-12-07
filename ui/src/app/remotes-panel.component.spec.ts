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
  const openMenu = async () => {
    el.querySelector<HTMLButtonElement>('button.more')!.click();
    await settle();
  };
  return { f, el, svc, settle, btn, openMenu };
}

describe('RemotesPanelComponent', () => {
  it('lists each remote with its address and link state', () => {
    const { el } = setup();
    expect(el.querySelector('.rname')!.textContent!.trim()).toBe('Box');
    expect(el.querySelector('.raddr')!.textContent!.trim()).toBe('sam@box.example.com');
    expect(el.querySelector('.chip')!.textContent!.trim()).toBe('Connected');
    expect(el.querySelector('.hmx-conn-dot')!.getAttribute('data-state')).toBe('connected');
  });

  it('shows a non-default port in the address', () => {
    const { el } = setup([{ ...box, daemonPort: 9000 }]);
    expect(el.querySelector('.raddr')!.textContent!.trim()).toBe('sam@box.example.com:9000');
  });

  it('says why a remote is offline', () => {
    const { el } = setup([box], { r1: { state: 'offline', error: 'daemon speaks protocol 2' } });
    expect(el.querySelector('.chip')!.textContent!.trim()).toBe('Offline');
    expect(el.querySelector('.rerr')!.textContent).toContain('daemon speaks protocol 2');
  });

  it('with no remotes it explains what one is and still offers Add', () => {
    const { el, btn } = setup([], {});
    expect(el.querySelector('.empty')!.textContent).toContain('hmux-daemon serve');
    expect(btn('Add remote')).toBeTruthy();
  });

  it('keeps row actions in one menu, closed until asked', async () => {
    const { el, openMenu } = setup();
    expect(el.querySelector('[role="menu"]')).toBeNull();
    expect(el.querySelector('button.more')!.getAttribute('aria-label')).toBe('Actions for Box');
    await openMenu();
    const items = [...el.querySelectorAll('[role="menuitem"]')].map((b) => b.textContent!.trim());
    expect(items).toEqual(['Test connection', 'Edit…', 'Remove…']);
  });

  it('Add remote opens the connect dialog', async () => {
    const { el, settle, btn } = setup([], {});
    btn('Add remote').click();
    await settle();
    expect(el.querySelector('hmx-remote-connect-dialog')!.textContent).toContain('Connect a remote');
  });

  it('Edit opens the dialog filled from the remote', async () => {
    const { el, settle, btn, openMenu } = setup([{ ...box, daemonPort: 9000 }]);
    await openMenu();
    btn('Edit…').click();
    await settle();
    expect(el.querySelector<HTMLInputElement>('input[aria-label="Address"]')!.value).toBe('sam@box.example.com:9000');
    expect(el.querySelector<HTMLInputElement>('input[aria-label="Name"]')!.value).toBe('Box');
  });

  it('removes only after the confirm dialog', async () => {
    const { el, svc, settle, btn, openMenu } = setup();
    await openMenu();
    btn('Remove…').click();
    await settle();
    expect(svc.remove).not.toHaveBeenCalled();
    expect(el.querySelector('hmx-confirm-dialog')!.textContent).toContain('Remove Box?');
    btn('Remove').click();
    await settle();
    expect(svc.remove).toHaveBeenCalledWith('r1');
  });

  it('tests a connection from the menu and reports it', async () => {
    const { el, svc, settle, btn, openMenu } = setup();
    await openMenu();
    btn('Test connection').click();
    await settle();
    expect(svc.test).toHaveBeenCalledWith('r1');
    expect(el.querySelector('.rtest')!.textContent).toContain('Works');
    svc.test.mockResolvedValueOnce('connection lost');
    await openMenu();
    btn('Test connection').click();
    await settle();
    expect(el.querySelector('.rtest')!.textContent).toContain('connection lost');
  });
});
