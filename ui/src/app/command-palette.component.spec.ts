import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { CommandPaletteComponent, PaletteEntry } from './command-palette.component';

@Component({
  imports: [CommandPaletteComponent],
  template: `<hmx-command-palette [items]="items()" [ticketRows]="rows()" (close)="closes = closes + 1" />`,
})
class Host {
  ran: string[] = [];
  closes = 0;
  rows = signal<((text: string) => PaletteEntry[]) | null>(null);
  readonly ticketRows = (text: string): PaletteEntry[] => [
    this.mk('write', 'New ticket', `Write “${text}”`),
    this.mk('plan', 'New ticket', `Plan “${text}” with Claude`, { cmdEnter: true, hint: '⌘↵' }),
  ];
  private mk = (id: string, group: PaletteEntry['group'], label: string, extra: Partial<PaletteEntry> = {}): PaletteEntry => ({
    id,
    group,
    label,
    run: () => this.ran.push(id),
    ...extra,
  });
  items = signal<PaletteEntry[]>([
    this.mk('agent:a1', 'Agents', 'sync-retry', { detail: 'Remux', hint: 'Running', agent: { id: 'a1', name: 'sync-retry', status: 'running' } }),
    this.mk('agent:b1', 'Agents', 'pantry import', { detail: 'Scran', hint: 'Needs you', agent: { id: 'b1', name: 'pantry import', status: 'needs_you' } }),
    this.mk('ws:w1', 'Workspaces', 'Remux', { detail: '~/dev/remux', hint: '⌥⌘1', tile: { initials: 'Re', colour: '#7aa2f7' } }),
    this.mk('new:shell', 'Actions', 'New Terminal', { icon: 'terminal', hint: '⇧⌘T' }),
    this.mk('settings', 'Actions', 'Settings', { icon: 'gear', hint: '⌘,' }),
  ]);
}

async function setup() {
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const input = () => el.querySelector<HTMLInputElement>('input')!;
  const items = () => Array.from(el.querySelectorAll<HTMLElement>('.item'));
  const labels = () => items().map((i) => i.querySelector('.label')!.textContent);
  const type = async (v: string) => {
    input().value = v;
    input().dispatchEvent(new Event('input'));
    f.detectChanges();
    await f.whenStable();
  };
  const key = async (k: string, extra: KeyboardEventInit = {}) => {
    const ev = new KeyboardEvent('keydown', { ...extra, key: k, bubbles: true, cancelable: true });
    input().dispatchEvent(ev);
    f.detectChanges();
    await f.whenStable();
    return ev;
  };
  return { f, el, input, items, labels, type, key, host: f.componentInstance };
}

describe('CommandPaletteComponent', () => {
  it('is a modal dialog with a focused search field', async () => {
    const { el, input } = await setup();
    expect(el.querySelector('[role=dialog][aria-modal=true]')).toBeTruthy();
    expect(document.activeElement).toBe(input());
  });

  it('lists everything grouped, with headings, icons and hints', async () => {
    const { el, labels, items } = await setup();
    expect(labels()).toEqual(['sync-retry', 'pantry import', 'Remux', 'New Terminal', 'Settings']);
    expect(Array.from(el.querySelectorAll('.group')).map((g) => g.textContent)).toEqual(['Agents', 'Workspaces', 'Actions']);
    expect(items()[0].querySelector('hmx-agent-icon .ic-claude')).toBeTruthy();
    expect(items()[2].querySelector('.tile')!.textContent).toBe('Re');
    expect(items()[3].querySelector('.hint')!.classList).toContain('mono');
    expect(items()[1].querySelector('.hint')!.classList).not.toContain('mono');
    expect(items()[0].classList).toContain('active');
  });

  it('fuzzy-filters by label and detail', async () => {
    const { type, labels, el } = await setup();
    await type('scran');
    expect(labels()).toEqual(['pantry import']);
    await type('nt');
    expect(labels()).toEqual(['New Terminal']);
    await type('zzz');
    expect(labels()).toEqual([]);
    expect(el.querySelector('.none')!.textContent).toContain('No matches');
  });

  it('arrows move (wrapping) and Enter runs then closes', async () => {
    const { key, items, host } = await setup();
    await key('ArrowDown');
    expect(items()[1].classList).toContain('active');
    await key('ArrowUp');
    await key('ArrowUp');
    expect(items()[4].classList).toContain('active');
    const ev = await key('Enter');
    expect(ev.defaultPrevented).toBe(true);
    expect(host.ran).toEqual(['settings']);
    expect(host.closes).toBe(1);
  });

  it('typing resets the highlight to the best match', async () => {
    const { key, type, items, host } = await setup();
    await key('ArrowDown');
    await type('re');
    expect(items()[0].classList).toContain('active');
    await key('Enter');
    expect(host.ran).toEqual(['agent:a1']);
  });

  it('Esc and a backdrop click close without running', async () => {
    const { key, el, host } = await setup();
    await key('Escape');
    expect(host.closes).toBe(1);
    const backdrop = el.querySelector<HTMLElement>('.backdrop')!;
    backdrop.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    expect(host.closes).toBe(2);
    // A press inside the dialog is not a backdrop click.
    el.querySelector('.dialog')!.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    expect(host.closes).toBe(2);
    expect(host.ran).toEqual([]);
  });

  it('click runs an item', async () => {
    const { items, host } = await setup();
    items()[2].click();
    expect(host.ran).toEqual(['ws:w1']);
    expect(host.closes).toBe(1);
  });
});

describe('CommandPaletteComponent ticket rows', () => {
  it('offers to write or plan what was typed, last', async () => {
    const { labels, type, host, f, key } = await setup();
    host.rows.set(host.ticketRows);
    f.detectChanges();
    await type('sync');
    expect(labels()).toEqual(['sync-retry']);
    await type('sync the notes');
    expect(labels()).toEqual(['Write “sync the notes”', 'Plan “sync the notes” with Claude']);
    await key('Enter');
    expect(host.ran).toEqual(['write']);
  });

  it('⌘↵ plans wherever the highlight is, and does nothing without a Plan row', async () => {
    const { type, host, f, key } = await setup();
    await type('zzz');
    await key('Enter', { metaKey: true });
    await type('sync');
    await key('Enter', { metaKey: true });
    expect(host.ran).toEqual([]);
    expect(host.closes).toBe(0);
    host.rows.set(host.ticketRows);
    f.detectChanges();
    await type('zzz');
    await key('Enter', { metaKey: true });
    expect(host.ran).toEqual(['plan']);
    expect(host.closes).toBe(1);
  });

  it('no rows without a board', async () => {
    const { labels, type } = await setup();
    await type('zzz');
    expect(labels()).toEqual([]);
  });
});
