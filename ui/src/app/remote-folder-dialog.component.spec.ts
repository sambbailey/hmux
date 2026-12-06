import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { HmuxApi, FsListingDto } from './api.service';
import { RemoteFolderDialogComponent } from './remote-folder-dialog.component';

const home: FsListingDto = {
  path: '/home/dev',
  parent: '/home',
  entries: [
    { name: 'api', isRepo: true },
    { name: 'notes', isRepo: false },
  ],
};
const api_: FsListingDto = { path: '/home/dev/api', parent: '/home/dev', entries: [{ name: 'src', isRepo: false }] };

@Component({
  imports: [RemoteFolderDialogComponent],
  template: `<hmx-remote-folder-dialog connectionId="r1" remoteName="Box" (chosen)="chosen.push($event)" (cancelled)="cancelled = cancelled + 1" />`,
})
class Host {
  chosen: string[] = [];
  cancelled = 0;
}

async function setup(fsList: (p: string, c: string) => Promise<FsListingDto>) {
  const api = { fsList: vi.fn(fsList) };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  await f.whenStable();
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
    f.detectChanges();
  };
  const names = () => Array.from(el.querySelectorAll('.entry .nm')).map((e) => e.textContent!.trim());
  return { f, el, api, settle, names, host: f.componentInstance };
}

describe('RemoteFolderDialogComponent', () => {
  it('opens on the remote home and lists its folders, marking repos', async () => {
    const { api, el, names } = await setup(async () => home);
    expect(api.fsList).toHaveBeenCalledWith('', 'r1');
    expect(el.querySelector('.cur')!.textContent!.trim()).toBe('/home/dev');
    expect(names()).toEqual(['api', 'notes']);
    expect(el.querySelectorAll('.entry .kind[data-repo="true"]').length).toBe(1);
    expect(el.querySelector('h2')!.textContent).toContain('Box');
  });

  it('opens a folder, goes up, and chooses the folder it is in', async () => {
    const { api, el, settle, names, host } = await setup(async (p) => (p === '/home/dev/api' ? api_ : home));
    el.querySelector<HTMLElement>('.entry')!.click();
    await settle();
    expect(api.fsList).toHaveBeenLastCalledWith('/home/dev/api', 'r1');
    expect(names()).toEqual(['src']);
    el.querySelector<HTMLElement>('.up')!.click();
    await settle();
    expect(api.fsList).toHaveBeenLastCalledWith('/home/dev', 'r1');
    el.querySelector<HTMLElement>('.entry')!.click();
    await settle();
    Array.from(el.querySelectorAll<HTMLElement>('button')).find((b) => b.textContent!.trim() === 'Choose this folder')!.click();
    expect(host.chosen).toEqual(['/home/dev/api']);
  });

  it('shows the error and stays put when a folder cannot be read', async () => {
    let n = 0;
    const { el, settle, names } = await setup(async () => {
      if (n++ === 0) return home;
      throw 'permission denied';
    });
    el.querySelector<HTMLElement>('.entry')!.click();
    await settle();
    expect(el.querySelector('.err')!.textContent).toContain('permission denied');
    expect(names()).toEqual(['api', 'notes']);
    expect(el.querySelector('.cur')!.textContent!.trim()).toBe('/home/dev');
  });

  it('cancels on Escape and on the button; the root has no Up', async () => {
    const { el, f, host, settle } = await setup(async () => ({ path: '/', parent: null, entries: [] }));
    expect(el.querySelector<HTMLButtonElement>('.up')!.disabled).toBe(true);
    el.querySelector('hmx-remote-folder-dialog')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(host.cancelled).toBe(1);
    Array.from(el.querySelectorAll<HTMLElement>('button')).find((b) => b.textContent!.trim() === 'Cancel')!.click();
    expect(host.cancelled).toBe(2);
    void f;
  });
});
