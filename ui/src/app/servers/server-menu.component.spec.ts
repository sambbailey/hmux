import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import type { ServerDto } from '../api.service';
import { ServerMenuComponent } from './server-menu.component';
import { fakeServers, server } from './testing';

async function setup(list: ServerDto[]) {
  TestBed.configureTestingModule({ providers: [fakeServers(list).provider] });
  const f = TestBed.createComponent(ServerMenuComponent);
  const el: HTMLElement = f.nativeElement;
  document.body.appendChild(el);
  const [pick, add] = [vi.fn(), vi.fn()];
  f.componentInstance.pick.subscribe(pick);
  f.componentInstance.add.subscribe(add);
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  await settle();
  const trigger = el.querySelector<HTMLButtonElement>('.new-term')!;
  trigger.click();
  await settle();
  const rows = () => [...el.querySelectorAll<HTMLButtonElement>('[role=menuitem]')];
  const key = async (k: string) => {
    document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  return { el, trigger, rows, key, settle, pick, add };
}

describe('ServerMenuComponent', () => {
  const two = [server(), server({ id: 'staging', name: 'staging', state: { kind: 'signIn' } })];
  afterEach(() => document.body.querySelectorAll('[ng-version]').forEach((e) => e.remove()));

  it('lists each server with its address, or what its connection waits for', async () => {
    const s = await setup(two);
    const cells = s.rows().map((r) => [r.querySelector('.name')!.textContent, r.querySelector('.r')?.textContent, r.querySelector('i')?.getAttribute('data-tone')]);
    expect(cells).toEqual([
      ['web-1', 'deploy@web-1.example.com', 'ok'],
      ['staging', 'Password needed', 'warn'],
      ['Add server…', undefined, undefined],
    ]);
  });

  it('a click opens one and closes the menu', async () => {
    const s = await setup(two);
    s.rows()[1].click();
    await s.settle();
    expect(s.pick.mock.calls).toEqual([['staging']]);
    expect(s.rows()).toEqual([]);
  });

  it('arrows go round, and the row with the keyboard is a button Enter presses', async () => {
    const s = await setup(two);
    expect(document.activeElement).toBe(s.rows()[0]);
    await s.key('ArrowUp');
    expect(document.activeElement).toBe(s.rows()[2]);
    await s.key('ArrowDown');
    await s.key('ArrowDown');
    expect(document.activeElement).toBe(s.rows()[1]);
    expect(s.rows()[1].tagName).toBe('BUTTON');
  });

  it('Esc closes it and gives the keyboard back', async () => {
    const s = await setup(two);
    await s.key('Escape');
    expect(s.rows()).toEqual([]);
    expect(document.activeElement).toBe(s.trigger);
  });

  it('Add server… asks for Settings, also with none saved', async () => {
    const s = await setup([]);
    expect(s.el.querySelector('.cap')!.textContent).toBe('No saved servers');
    s.rows()[0].click();
    expect(s.add).toHaveBeenCalledTimes(1);
  });
});
