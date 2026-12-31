import { TicketDto, WaitDto } from '../api.service';

/**
 * What a ticket starts after. An older server sends no list, only the one
 * ticket it could name.
 */
export function waitsOf(t: TicketDto): WaitDto[] {
  if (t.waitsFor) return t.waitsFor;
  const id = t.startsAfter;
  if (!t.waiting || id == null) return [];
  return [{ label: `T-${id}`, ticketId: id, status: 'Not done yet', done: false, problem: null }];
}

/** What goes before name `i` of `n` in "A, B and C". */
export function nameGap(i: number, n: number): string {
  if (i === 0) return '';
  return i === n - 1 ? ' and ' : ', ';
}

/** `A`, `A and B`, `A, B and C`. */
export function joinNames(names: string[]): string {
  return names.map((name, i) => nameGap(i, names.length) + name).join('');
}

/** Why a ticket's wait needs the owner, if it does. */
export function waitProblem(t: { waitsFor?: WaitDto[] }): string | null {
  return t.waitsFor?.find((w) => w.problem)?.problem ?? null;
}
