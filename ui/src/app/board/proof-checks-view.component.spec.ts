import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, ProofCheckDto } from '../api.service';
import { ProofChecksViewComponent } from './proof-checks-view.component';

const check = (ticketId: number, over: Partial<ProofCheckDto> = {}): ProofCheckDto => ({
  proofId: ticketId * 10, index: 1, ticketId, title: 'T', text: `criterion ${ticketId}`, result: 'needs_you', saw: 'a judgement', endedMs: 0, deleted: false, ...over,
});

async function setup(checks: ProofCheckDto[], over: Record<string, unknown> = {}) {
  const api = {
    ticketProofLooked: vi.fn(async () => {}),
    ticketCreate: vi.fn(async () => ({ id: 55 })),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(ProofChecksViewComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('checks', checks);
  const opened: number[] = [];
  let changed = 0;
  f.componentInstance.openTicket.subscribe((id) => opened.push(id));
  f.componentInstance.changed.subscribe(() => changed++);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const settle = async () => {
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  const rows = () => [...el.querySelectorAll('.look')];
  const click = async (row: number, label: string) => {
    [...rows()[row].querySelectorAll('button')].find((b) => b.textContent!.trim() === label)!.click();
    f.detectChanges();
    await settle();
  };
  return { f, el, api, rows, click, opened, changed: () => changed };
}

describe('ProofChecksViewComponent', () => {
  it('lists each thing to look at, and says when there is nothing', async () => {
    const { rows } = await setup([check(41), check(38, { result: 'needs_mac', saw: 'Dock' })]);
    expect(rows().map((r) => r.textContent!.replace(/\s+/g, ' '))).toEqual([
      expect.stringContaining('T-41criterion 41Needs you · a judgement'),
      expect.stringContaining('T-38criterion 38Needs a Mac · Dock'),
    ]);
    TestBed.resetTestingModule();
    expect((await setup([])).el.textContent).toContain('Nothing to check.');
  });

  it('Looks right takes the row away at once', async () => {
    const { rows, click, api, changed } = await setup([check(41)]);
    await click(0, 'Looks right');
    expect(api.ticketProofLooked).toHaveBeenCalledWith('w1', 410, 1);
    expect(rows().length).toBe(0);
    expect(changed()).toBe(1);
  });

  it('and puts it back with the error when that fails', async () => {
    const { rows, click, el } = await setup([check(41)], { ticketProofLooked: vi.fn(async () => { throw new Error('database is busy'); }) });
    await click(0, 'Looks right');
    expect(rows().length).toBe(1);
    expect(el.querySelector('[role="alert"]')!.textContent).toContain('database is busy');
  });

  it('Follow up makes a draft, marks it looked and opens the draft; Open opens the ticket', async () => {
    const { click, api, opened } = await setup([check(41), check(42)]);
    await click(1, 'Open');
    await click(0, 'Follow up…');
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Follow up on T-41: criterion 41', 'a judgement', '', [], true);
    expect(api.ticketProofLooked).toHaveBeenCalledWith('w1', 410, 1);
    expect(opened).toEqual([42, 55]);
  });

  it('a deleted ticket keeps what to check but cannot be opened', async () => {
    const { el } = await setup([check(41, { deleted: true })]);
    expect([...el.querySelectorAll('button')].map((b) => b.textContent!.trim())).toEqual(['Follow up…', 'Looks right']);
  });
});
