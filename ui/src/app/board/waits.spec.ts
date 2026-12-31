import { describe, expect, it } from 'vitest';
import { TicketDto, WaitDto } from '../api.service';
import { joinNames, waitProblem, waitsOf } from './waits';

const wait = (label: string, over: Partial<WaitDto> = {}): WaitDto => ({ label, ticketId: null, status: 'Not merged yet', done: false, problem: null, ...over });
const ticket = (over: Partial<TicketDto>) => over as TicketDto;

describe('waits', () => {
  it('joins one, two and three names', () => {
    expect(joinNames([])).toBe('');
    expect(joinNames(['A'])).toBe('A');
    expect(joinNames(['A', 'B'])).toBe('A and B');
    expect(joinNames(['A', 'B', 'C'])).toBe('A, B and C');
  });

  it('takes the list the server sends', () => {
    const list = [wait('T-37', { ticketId: 37 }), wait('planning-page')];
    expect(waitsOf(ticket({ waiting: true, startsAfter: 37, waitsFor: list }))).toBe(list);
  });

  it('makes one entry for an older server', () => {
    expect(waitsOf(ticket({ waiting: true, startsAfter: 3 }))).toEqual([wait('T-3', { ticketId: 3, status: 'Not done yet' })]);
    expect(waitsOf(ticket({ waiting: false, startsAfter: 3 }))).toEqual([]);
    expect(waitsOf(ticket({ waiting: true, startsAfter: null }))).toEqual([]);
  });

  it('finds the first problem', () => {
    expect(waitProblem({})).toBeNull();
    expect(waitProblem({ waitsFor: [wait('a')] })).toBeNull();
    expect(waitProblem({ waitsFor: [wait('a'), wait('b', { problem: 'gone' }), wait('c', { problem: 'too' })] })).toBe('gone');
  });
});
