import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { WorkspaceRailComponent } from './workspace-rail.component';
import { WorkspaceDto } from './api.service';

const ws = (id: string, name: string, statuses: string[]): WorkspaceDto => ({
  id,
  name,
  path: `/p/${id}`,
  agents: statuses.map((s, i) => ({ id: `${id}-${i}`, name: `a${i}`, status: s })),
});

@Component({
  imports: [WorkspaceRailComponent],
  template: `<hty-workspace-rail
    [workspaces]="wss()"
    [selectedId]="sel()"
    (select)="selected.push($event)"
    (add)="adds = adds + 1"
    (reorder)="reorders.push($event)"
    (contextMenu)="menus.push($event)"
    [settingsOpen]="settingsOpen()"
    (openSettings)="settingsClicks = settingsClicks + 1"
  />`,
})
class Host {
  wss = signal([
    ws('w1', 'Remux', ['needs_you', 'needs_you', 'running']),
    ws('w2', 'Scran', ['done']),
    ws('w3', 'Census', ['running']),
    ws('w4', 'Quiet', ['idle']),
  ]);
  sel = signal<string | null>('w2');
  selected: string[] = [];
  reorders: string[][] = [];
  menus: WorkspaceDto[] = [];
  adds = 0;
  settingsOpen = signal(false);
  settingsClicks = 0;
}

function setup() {
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  const tiles = () => Array.from(el.querySelectorAll<HTMLElement>('button.tile'));
  return { f, el, tiles, host: f.componentInstance };
}

describe('WorkspaceRailComponent', () => {
  it('renders a tile per workspace plus the add tile', () => {
    const { el, tiles } = setup();
    expect(tiles().length).toBe(4);
    expect(tiles().map((t) => t.querySelector('.face')!.textContent!.trim())).toEqual(['Re', 'Sc', 'Ce', 'Qu']);
    expect(tiles()[0].title).toBe('Remux');
    expect(tiles()[0].getAttribute('aria-label')).toContain('Remux');
    expect(el.querySelector('button.add')).toBeTruthy();
  });

  it('marks the selected tile', () => {
    const { tiles } = setup();
    expect(tiles().map((t) => t.classList.contains('selected'))).toEqual([false, true, false, false]);
  });

  it('shows state visuals by priority', () => {
    const { tiles } = setup();
    expect(tiles()[0].dataset['state']).toBe('needs_you');
    expect(tiles()[0].querySelector('.badge')!.textContent!.trim()).toBe('2');
    expect(tiles()[1].querySelector('.dot')).toBeTruthy();
    expect(tiles()[2].querySelector('.ring')).toBeTruthy();
    expect(tiles()[3].querySelector('.badge, .dot, .ring')).toBeNull();
  });

  it('emits select, contextMenu and add', () => {
    const { el, tiles, host } = setup();
    tiles()[2].click();
    expect(host.selected).toEqual(['w3']);
    const ev = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    tiles()[0].dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    expect(host.menus.map((w) => w.id)).toEqual(['w1']);
    el.querySelector<HTMLElement>('button.add')!.click();
    expect(host.adds).toBe(1);
  });

  it('emits the new id order on drop', () => {
    const { tiles, host } = setup();
    const drag = (type: string) => {
      const e = new Event(type, { bubbles: true, cancelable: true }) as any;
      e.dataTransfer = { setData() {}, effectAllowed: '', dropEffect: '' };
      return e;
    };
    tiles()[0].dispatchEvent(drag('dragstart'));
    tiles()[2].dispatchEvent(drag('drop'));
    expect(host.reorders).toEqual([['w2', 'w3', 'w1', 'w4']]);
  });

  it('pins a settings button below the tiles that emits openSettings', () => {
    const { f, el, host } = setup();
    const gear = el.querySelector<HTMLButtonElement>('button.settings')!;
    expect(gear).toBeTruthy();
    expect(gear.title).toBe('Settings (⌘,)');
    expect(gear.getAttribute('aria-label')).toBe('Settings');
    expect(gear.getAttribute('draggable')).not.toBe('true');
    expect(gear.closest('nav')).toBeNull();
    expect(gear.classList.contains('active')).toBe(false);
    expect(gear.getAttribute('aria-pressed')).toBe('false');
    gear.click();
    expect(host.settingsClicks).toBe(1);
    host.settingsOpen.set(true);
    f.detectChanges();
    expect(gear.classList.contains('active')).toBe(true);
    expect(gear.getAttribute('aria-pressed')).toBe('true');
  });
});
