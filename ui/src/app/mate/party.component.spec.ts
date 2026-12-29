import { TestBed } from '@angular/core/testing';
import type { PartyMember } from '../subagent-names.service';
import { PartyComponent, partyFit, partyMost, partyShown } from './party.component';

const member = (i: number, dot: PartyMember['dot'] = 'idle'): PartyMember => ({ id: `${i}`, name: `m${i}`, job: 'plain', look: 'cat', dot });
const team = (n: number, needs: number[] = []) => Array.from({ length: n }, (_, i) => member(i + 1, needs.includes(i + 1) ? 'needs_you' : 'idle'));
const ids = (l: PartyMember[]) => l.map((m) => Number(m.id));

describe('partyShown', () => {
  it('shows eight, the rest behind +N', () => {
    expect(ids(partyShown(team(8)).shown)).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
    expect(partyShown(team(8)).more).toEqual([]);
    expect(ids(partyShown(team(10)).more)).toEqual([9, 10]);
  });

  it('never hides one that needs you, keeping the order', () => {
    const { shown, more } = partyShown(team(10, [10]));
    expect(ids(shown)).toEqual([1, 2, 3, 4, 5, 6, 7, 10]);
    expect(ids(more)).toEqual([8, 9]);
    const all = [1, 2, 3, 4, 5, 6, 7, 8, 9];
    expect(ids(partyShown(team(10, all)).shown)).toEqual(all);
  });
});

describe('partyFit', () => {
  it('shows all names or none', () => {
    expect(partyFit([50, 50], 116)).toBe(true);
    expect(partyFit([50, 50], 115)).toBe(false);
  });
});

describe('partyMost', () => {
  // Characters are 20 wide, 16 apart; "+N" takes 24; one that needs you adds 6 and its "!".
  it('keeps eight while they fit', () => {
    expect(partyMost(team(4), 4, 128)).toBe(8);
    expect(partyMost(team(10), 4, 8 * 20 + 24 + 8 * 16)).toBe(8);
  });

  it('shows fewer until "+N" fits too', () => {
    const room = 5 * 20 + 24 + 5 * 16;
    expect(partyMost(team(10), 4, room)).toBe(5);
    expect(partyMost(team(10), 4, room - 1)).toBe(4);
    expect(partyMost(team(4), 4, 127)).toBe(2);
  });

  it('counts the one that needs you, which is always shown', () => {
    const room = 5 * 20 + 24 + 5 * 16 + 10;
    expect(partyMost(team(10, [10]), 4, room)).toBe(5);
    expect(ids(partyShown(team(10, [10]), 5).shown)).toEqual([1, 2, 3, 4, 10]);
    expect(ids(partyShown(team(10, [9, 10]), 0).shown)).toEqual([9, 10]);
    expect(partyMost(team(10, [10]), 4, 0)).toBe(0);
  });
});

describe('hmx-party', () => {
  function render(members: PartyMember[]) {
    const f = TestBed.createComponent(PartyComponent);
    f.componentRef.setInput('members', members);
    const opened: string[] = [];
    f.componentInstance.opened.subscribe((id) => opened.push(id));
    f.detectChanges();
    return { f, el: f.nativeElement as HTMLElement, opened };
  }

  it('has a button per member, saying its name and state; only one that needs you wears the !', () => {
    const { el, opened } = render([{ id: 'a', name: 'Tests', job: 'tests', look: 'owl', dot: 'needs_you' }, { id: 'b', name: 'ui', job: 'frontend', look: 'fox', dot: 'running' }]);
    const buttons = [...el.querySelectorAll<HTMLButtonElement>('button')];
    expect(buttons.map((b) => [b.getAttribute('aria-label'), b.title])).toEqual([['Tests, needs you', 'Tests, needs you'], ['ui, working', 'ui, working']]);
    expect(buttons.map((b) => b.querySelector('.bang')?.textContent ?? null)).toEqual(['!', null]);
    expect(buttons.map((b) => b.querySelector('.dot')!.getAttribute('data-dot'))).toEqual(['needs_you', 'running']);
    buttons[1].click();
    expect(opened).toEqual(['b']);
  });

  it('+N opens a list of the rest', () => {
    const { f, el, opened } = render(team(10));
    expect(el.querySelector('.hmx-pop')).toBeNull();
    const more = el.querySelector<HTMLButtonElement>('.more')!;
    expect(more.textContent!.trim()).toBe('+2');
    more.click();
    f.detectChanges();
    const rows = [...el.querySelectorAll<HTMLButtonElement>('.hmx-pop button')];
    expect(rows.map((r) => r.getAttribute('aria-label'))).toEqual(['m9, idle', 'm10, idle']);
    rows[1].click();
    f.detectChanges();
    expect(opened).toEqual(['10']);
    expect(el.querySelector('.hmx-pop')).toBeNull();
  });
});
