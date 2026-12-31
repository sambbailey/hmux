import { Type, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import type { ServerDto } from '../api.service';
import { RemoteDto, RemotesService } from '../remotes.service';
import { ServerDialogComponent } from './server-dialog.component';
import { ServerPageComponent } from './server-page.component';
import { ServersPanelComponent } from './servers-panel.component';
import { STATES, fakeServers, server } from './testing';

async function render<T>(type: Type<T>, list: ServerDto[], inputs: Record<string, unknown> = {}, available: string[] = [], remotes: Partial<RemoteDto>[] = []) {
  const { svc, provider } = fakeServers(list, available);
  TestBed.configureTestingModule({ providers: [provider, { provide: RemotesService, useValue: { remotes: signal(remotes) } }] });
  const f = TestBed.createComponent(type);
  for (const [k, v] of Object.entries(inputs)) f.componentRef.setInput(k, v);
  const el: HTMLElement = f.nativeElement;
  document.body.appendChild(el);
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  await settle();
  const text = (sel: string, root: Element = el) => root.querySelector(sel)?.textContent!.replace(/\s+/g, ' ').trim() ?? null;
  const press = async (label: string, root: Element = el) => {
    const b = [...root.querySelectorAll<HTMLButtonElement>('button')].find((x) => x.getAttribute('aria-label') === label || x.textContent!.trim() === label);
    if (!b) throw new Error(`no button ${label}`);
    b.click();
    await settle();
  };
  const field = (name: string) => el.querySelector<HTMLInputElement>(`[data-field="${name}"]`)!;
  const type_ = async (name: string, value: string) => {
    field(name).value = value;
    field(name).dispatchEvent(new Event('input'));
    await settle();
  };
  return { c: f.componentInstance, el, svc, settle, text, press, field, type: type_ };
}
afterEach(() => document.body.querySelectorAll('[ng-version]').forEach((e) => e.remove()));

describe('ServersPanelComponent', () => {
  const all = STATES.map((state) => server({ id: state.kind, name: state.kind, state }));

  it('each server has its state, and the button that fits', async () => {
    const s = await render(ServersPanelComponent, all);
    const rows = [...s.el.querySelectorAll('[data-server]')].map((r) => [s.text('hmx-server-state', r), s.text('.act', r)]);
    expect(rows).toEqual([
      ['Connected', null], ['Connecting…', null], ['Password needed', 'Sign in'], ['Host key changed', null], ['Offline. Operation timed out', 'Try again'], ['Not connected', null],
    ]);
  });

  it('Sign in and Try again act on their own server', async () => {
    const s = await render(ServersPanelComponent, all);
    const [signIn, open] = [vi.fn(), vi.fn()];
    s.c.signIn.subscribe(signIn);
    s.c.open.subscribe(open);
    await s.press('Sign in to signIn');
    await s.press('Try again offline');
    await s.press('connected settings');
    expect(signIn).toHaveBeenCalledWith('signIn');
    expect(s.svc.tryAgain).toHaveBeenCalledWith('offline');
    expect(open.mock.calls).toEqual([['connected']]);
  });

  it('offers the ssh config’s hosts, then another server', async () => {
    const s = await render(ServersPanelComponent, [], {}, ['bastion', 'nas']);
    expect([...s.el.querySelectorAll('.name')].map((n) => n.textContent)).toEqual(['bastion', 'nas', 'Another server']);
    await s.press('Add bastion');
    expect([s.field('name').value, s.field('address').value]).toEqual(['bastion', 'bastion']);
  });

  it('offers a remote’s machine once, with its name and user, until it is saved', async () => {
    const remotes = [
      { id: 'r1', name: 'Studio', sshHost: 'studio', sshUser: 'sam' },
      { id: 'r2', name: 'Studio 2', sshHost: 'studio', sshUser: 'sam' },
      { id: 'r3', name: 'Box', sshHost: 'box' },
      { id: 'r4', name: 'Web', sshHost: 'web-1.example.com' },
    ];
    const s = await render(ServersPanelComponent, [server()], {}, ['nas', 'studio'], remotes);
    const rows = [...s.el.querySelectorAll('[data-host]')].map((b) => b.closest('.hmx-set-line')!);
    expect(rows.map((r) => [s.text('.name', r), s.text('.hmx-set-st', r)])).toEqual([
      ['Studio', 'From your remotes'], ['Box', 'From your remotes'], ['nas', 'From your SSH config'], ['Another server', 'Any machine you can reach with SSH'],
    ]);
    await s.press('Add Studio');
    expect([s.field('name').value, s.field('address').value]).toEqual(['Studio', 'sam@studio']);
    await s.press('Add', s.el.querySelector('form')!);
    expect(s.svc.add).toHaveBeenCalledWith({ name: 'Studio', address: 'sam@studio', stayConnected: 'always' });
  });
});

describe('ServerPageComponent', () => {
  it('shows what ssh said in full', async () => {
    for (const state of STATES.filter((x) => 'message' in x)) {
      TestBed.resetTestingModule();
      const s = await render(ServerPageComponent, [server({ state })], { id: 'web-1' });
      expect(s.text('.why')).toBe((state as { message: string }).message);
      await s.press('Try again');
      expect(s.svc.tryAgain).toHaveBeenCalledWith('web-1');
    }
  });

  it('saves when it connects, and leaves the rest', async () => {
    const s = await render(ServerPageComponent, [server({ folder: '/srv/shop' })], { id: 'web-1' });
    await s.press('Always');
    expect(s.svc.edit).not.toHaveBeenCalled();
    await s.press('After first use');
    expect(s.svc.edit).toHaveBeenCalledWith('web-1', { name: 'web-1', address: 'deploy@web-1.example.com', folder: '/srv/shop', stayConnected: 'afterFirstUse' });
  });

  it('removing asks, and names the open shells', async () => {
    const s = await render(ServerPageComponent, [server({ openTabs: 2 })], { id: 'web-1' });
    const back = vi.fn();
    s.c.back.subscribe(back);
    await s.press('Remove…');
    expect(s.svc.remove).not.toHaveBeenCalled();
    const dialog = s.el.querySelector('hmx-confirm-dialog')!;
    expect(s.text('.body', dialog)).toBe('Closes its 2 open shells. Your SSH config stays as it is.');
    await s.press('Remove', dialog);
    expect(s.svc.remove).toHaveBeenCalledWith('web-1');
    expect(back).toHaveBeenCalledTimes(1);
  });

  it('a removal that fails says so and stays', async () => {
    const s = await render(ServerPageComponent, [server()], { id: 'web-1' });
    const back = vi.fn();
    s.c.back.subscribe(back);
    s.svc.remove.mockRejectedValueOnce('disk full');
    await s.press('Remove…');
    await s.press('Remove', s.el.querySelector('hmx-confirm-dialog')!);
    expect(s.text('[role=alert]')).toBe('disk full');
    expect(back).not.toHaveBeenCalled();
  });
});

describe('ServerDialogComponent', () => {
  it('says where keys come from and what a held connection allows', async () => {
    const s = await render(ServerDialogComponent, []);
    expect([...s.el.querySelectorAll('p')].map((p) => p.textContent)).toEqual([
      'Keys, ports and jump hosts come from your SSH config.',
      'While connected, programs on this Mac, agents included, can open a shell there without a password.',
    ]);
  });

  it('adds one, named after its host when it has no name', async () => {
    const s = await render(ServerDialogComponent, []);
    const closed = vi.fn();
    s.c.closed.subscribe(closed);
    await s.type('address', ' ci@build.example.com ');
    await s.press('Add');
    expect(s.svc.add).toHaveBeenCalledWith({ name: 'build.example.com', address: 'ci@build.example.com', stayConnected: 'always' });
    expect(closed).toHaveBeenCalledWith('new');
  });

  it('a refused address is said under it, and the dialog stays', async () => {
    const s = await render(ServerDialogComponent, [], { startAddress: 'nas' });
    const closed = vi.fn();
    s.c.closed.subscribe(closed);
    s.svc.add.mockRejectedValueOnce('Use user@host.');
    await s.press('Add');
    expect(s.text('#hmx-sd-error')).toBe('Use user@host.');
    expect(closed).not.toHaveBeenCalled();
    expect(s.field('address').disabled).toBe(false);
  });

  it('another address asks first when shells are open', async () => {
    const it_ = server({ openTabs: 1 });
    const s = await render(ServerDialogComponent, [it_], { server: it_ });
    await s.type('address', 'other.example.com');
    await s.press('Save');
    expect(s.svc.edit).not.toHaveBeenCalled();
    const dialog = s.el.querySelector('hmx-confirm-dialog')!;
    expect(s.text('.body', dialog)).toBe('The open shell on web-1 ends. Its tab stays.');
    await s.press('Change address', dialog);
    expect(s.svc.edit).toHaveBeenCalledWith('web-1', { name: 'web-1', address: 'other.example.com', stayConnected: 'always' });
  });

  it('with none open, or the same address, it just saves', async () => {
    for (const [openTabs, address] of [[0, 'other.example.com'], [2, 'deploy@web-1.example.com']] as const) {
      TestBed.resetTestingModule();
      const it_ = server({ openTabs });
      const s = await render(ServerDialogComponent, [it_], { server: it_ });
      await s.type('address', address);
      await s.press('Save');
      expect(s.el.querySelector('hmx-confirm-dialog')).toBeNull();
      expect(s.svc.edit).toHaveBeenCalledTimes(1);
    }
  });
});
