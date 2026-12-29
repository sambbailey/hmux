import { Component, signal, viewChild } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { CommandMenuComponent, MenuSection } from './command-menu.component';

const sections = (): MenuSection[] => [
  {
    heading: 'Commands',
    note: 'Signed in as a@b.c',
    rows: [
      { id: 'a', label: 'a', enabled: false },
      { id: 'b', label: 'b', enabled: true, hint: 'h' },
      { id: 'c', label: 'c', enabled: false },
      { id: 'd', label: 'd', enabled: true, mono: true, description: 'desc' },
    ],
  },
];

@Component({
  imports: [CommandMenuComponent],
  template: `<hmx-command-menu [sections]="s()" (picked)="got.push($event)" (closed)="closed = closed + 1" />`,
})
class Host {
  s = signal<MenuSection[]>(sections());
  got: string[] = [];
  closed = 0;
  menu = viewChild.required(CommandMenuComponent);
}

function setup(s: MenuSection[] = sections()) {
  const f = TestBed.createComponent(Host);
  f.componentInstance.s.set(s);
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  const active = () => el.querySelector('[role=option].active')?.getAttribute('data-id');
  return { f, el, host: f.componentInstance, menu: f.componentInstance.menu(), active };
}

describe('CommandMenuComponent', () => {
  it('starts on first enabled row', () => {
    const { active, el } = setup();
    expect(active()).toBe('b');
    expect(el.querySelector('[role=listbox]')).toBeTruthy();
    expect(el.querySelector('[data-id=b]')!.getAttribute('aria-selected')).toBe('true');
  });

  it('move skips disabled rows and stops at ends', () => {
    const { f, active, menu } = setup();
    menu.move(1);
    f.detectChanges();
    expect(active()).toBe('d');
    menu.move(1);
    f.detectChanges();
    expect(active()).toBe('d');
    menu.move(-1);
    menu.move(-1);
    f.detectChanges();
    expect(active()).toBe('b');
  });

  it('pickActive emits the active id', () => {
    const { host, menu } = setup();
    expect(menu.pickActive()).toBe(true);
    expect(host.got).toEqual(['b']);
  });

  it('pickActive is false when no row is enabled', () => {
    const { host, menu } = setup([{ rows: [{ id: 'x', label: 'x', enabled: false }] }]);
    expect(menu.pickActive()).toBe(false);
    expect(host.got).toEqual([]);
  });

  it('renders headings and note', () => {
    const { el } = setup();
    expect(el.textContent).toContain('Commands');
    expect(el.querySelector('.note')!.textContent).toContain('Signed in as a@b.c');
    expect(el.querySelector('[data-id=d] .label')!.classList.contains('mono')).toBe(true);
  });

  it('Esc emits closed when focused', () => {
    const { f, el, host } = setup();
    el.querySelector<HTMLElement>('[role=listbox]')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    f.detectChanges();
    expect(host.closed).toBe(1);
  });

  it('own keydown moves and picks', () => {
    const { f, el, host } = setup();
    const lb = el.querySelector<HTMLElement>('[role=listbox]')!;
    lb.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    lb.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    f.detectChanges();
    expect(host.got).toEqual(['d']);
  });

  it('resets active row when sections change', () => {
    const { f, host, active, menu } = setup();
    menu.move(1);
    f.detectChanges();
    expect(active()).toBe('d');
    // The same rows again (a new time, a new object): the highlight stays.
    host.s.set(sections());
    f.detectChanges();
    expect(active()).toBe('d');
    const [other] = sections();
    host.s.set([{ ...other, rows: [...other.rows, { id: 'e', label: 'e', enabled: true }] }]);
    f.detectChanges();
    expect(active()).toBe('b');
  });

  it('exposes the active row dom id for aria-activedescendant', () => {
    const { f, el, menu } = setup();
    expect(menu.activeDomId()).toBe('hmx-cmd-b');
    expect(el.querySelector('#hmx-cmd-b')).not.toBeNull();
    menu.move(1);
    f.detectChanges();
    expect(menu.activeDomId()).toBe('hmx-cmd-d');
    expect(el.querySelector('[role=listbox]')!.id).toBe(menu.listId());
  });

  it('focus() focuses the listbox', () => {
    const { el, menu } = setup();
    document.body.appendChild(el);
    menu.focus();
    expect(document.activeElement).toBe(el.querySelector('[role=listbox]'));
    el.remove();
  });

  it('rows show the label only', () => {
    const { el } = setup();
    expect(el.querySelector('[data-id=d]')!.textContent!.trim()).toBe('d');
    expect(el.querySelector('[data-id=b]')!.textContent!.trim()).toBe('b');
  });

  it('card shows the active row hint with its label, follows move, and is linked', () => {
    const { f, el, menu } = setup();
    const lb = el.querySelector('[role=listbox]')!;
    const card = () => el.querySelector<HTMLElement>('.card');
    expect(card()!.textContent).toContain('b h');
    expect(lb.getAttribute('aria-describedby')).toBe(card()!.id);
    menu.move(1);
    f.detectChanges();
    expect(card()!.textContent).toContain('desc');
    expect(card()!.textContent).not.toContain('b h');
  });

  it('no card when the active row has neither description nor hint', () => {
    const { el } = setup([{ rows: [{ id: 'x', label: 'x', enabled: true }] }]);
    expect(el.querySelector('.card')).toBeNull();
    expect(el.querySelector('[role=listbox]')!.hasAttribute('aria-describedby')).toBe(false);
  });
});
