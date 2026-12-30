import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, ProofCriterionDto, ProofViewDto } from '../api.service';
import { ProofSectionComponent } from './proof-section.component';

const criterion = (text: string, over: Partial<ProofCriterionDto> = {}): ProofCriterionDto => ({
  text, ownReading: false, result: 'proved', expected: null, saw: `saw ${text}`, script: `script ${text}`,
  keeps: false, shots: [], output: `output ${text}`, lookedMs: null, ...over,
});

const view = (over: Partial<ProofViewDto> = {}): ProofViewDto => ({
  proofId: 7, sha: '94b0d74c1f2e8a9b', startedMs: 0, endedMs: 11 * 60_000, round: 0, maxRounds: 2, outcome: 'partly', reason: null,
  criteria: [
    criterion('Push stays in view', { shots: ['a-1-at-700.png'] }),
    criterion('Resizing feels smooth', { result: 'needs_you', script: null, output: '' }),
  ],
  findings: [], notes: [], ...over,
});

const sentBack = () => view({
  outcome: 'failed', round: 1,
  criteria: [
    criterion('A name shortens'),
    criterion('Push stays in view', { result: 'failed', expected: 'Push can be clicked.', saw: 'it is cut off.' }),
  ],
  findings: [
    { rule: 'layout', what: 'overflow at 700 px', screen: 'Git', shot: 'f-700.png', old: false },
    { rule: 'styles', what: 'an old colour', screen: null, shot: null, old: true },
  ],
});

async function settle(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await f.whenStable();
  await new Promise((r) => setTimeout(r));
  f.detectChanges();
}

async function setup(proof: ProofViewDto | null) {
  const api = {
    ticketProofGet: vi.fn(async () => proof),
    ticketProofPicture: vi.fn(async (_w: string, _id: number, file: string) => `data:image/png;base64,${file}`),
    ticketProofLooked: vi.fn(async () => {
      proof = { ...proof!, criteria: proof!.criteria.map((c, i) => (i === 1 ? { ...c, lookedMs: 1 } : c)) };
    }),
    ticketCreate: vi.fn(async () => ({ id: 55 })),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(ProofSectionComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('ticketId', 41);
  f.componentRef.setInput('version', 1);
  const opened: number[] = [];
  f.componentInstance.openTicket.subscribe((id) => opened.push(id));
  document.body.appendChild(f.nativeElement);
  f.detectChanges();
  await settle(f);
  await settle(f);
  const el = f.nativeElement as HTMLElement;
  const rows = () => [...el.querySelectorAll<HTMLButtonElement>('button.crit')];
  const button = (label: string) => [...el.querySelectorAll('button')].find((b) => b.textContent!.trim() === label)!;
  const click = async (b: HTMLElement) => {
    b.click();
    await settle(f);
    await settle(f);
  };
  const text = () => el.textContent!.replace(/\s+/g, ' ');
  return { f, el, api, rows, button, click, text, opened };
}

describe('ProofSectionComponent', () => {
  it('shows nothing without a proof', async () => {
    const { el } = await setup(null);
    expect(el.textContent!.trim()).toBe('');
  });

  it('merged: counts, the short commit, the time, and every row closed', async () => {
    const { text, rows, api, el } = await setup(view());
    expect(text()).toContain('1 of 2 proved · 1 needs you');
    expect(text()).toContain('94b0d74 · 11m');
    expect(rows().map((r) => r.getAttribute('aria-expanded'))).toEqual(['false', 'false']);
    expect(el.querySelectorAll('.rule').length).toBe(4);
    expect(api.ticketProofPicture).not.toHaveBeenCalled();
  });

  it('pictures load once a row is opened, one row at a time, and open full size', async () => {
    const { rows, click, api, el, button } = await setup(view());
    await click(rows()[0]);
    expect(api.ticketProofPicture).toHaveBeenCalledWith('w1', 41, 'a-1-at-700.png');
    expect(el.querySelector('figcaption')!.textContent).toBe('at 700');
    await click(el.querySelector<HTMLElement>('.shots button')!);
    expect(el.querySelector('.hmx-ask-full img')).not.toBeNull();
    await click(button('Close'));
    expect(el.querySelector('.hmx-ask-full')).toBeNull();
    await click(button('Script'));
    expect(el.querySelector('pre')!.textContent).toBe('script Push stays in view');
    await click(button('Output'));
    expect(el.querySelector('pre')!.textContent).toBe('output Push stays in view');
    await click(rows()[1]);
    expect(rows().map((r) => r.getAttribute('aria-expanded'))).toEqual(['false', 'true']);
    expect(el.querySelector('pre')).toBeNull();
  });

  it('sent back: the failed row is open with what was expected and seen', async () => {
    const { text, rows, click, el, button } = await setup(sentBack());
    expect(text()).toContain('1 of 2 failed · round 1 of 2 · sent back');
    expect(rows().map((r) => r.getAttribute('aria-expanded'))).toEqual(['false', 'true']);
    expect(text()).toContain('Expected: Push can be clicked. Seen: it is cut off.');
    await click(el.querySelector<HTMLElement>('button.rule')!);
    expect(text()).toContain('overflow at 700 px');
    expect(text()).not.toContain('an old colour');
    await click(button('1 old problem'));
    expect(text()).toContain('an old colour');
  });

  it('the last round does not say sent back', async () => {
    const { text } = await setup({ ...sentBack(), round: 2 });
    expect(text()).toContain('round 2 of 2');
    expect(text()).not.toContain('sent back');
  });

  it('nothing to run shows only the reason', async () => {
    const { text, rows, el } = await setup(view({ outcome: 'nothing_to_run', reason: 'Only documents changed.', criteria: [] }));
    expect(text()).toContain('Only documents changed.');
    expect(rows().length).toBe(0);
    expect(el.querySelector('.rule')).toBeNull();
  });

  it('Looks right marks it looked; Follow up makes a draft and opens it', async () => {
    const { rows, click, button, api, text, opened } = await setup(view());
    await click(rows()[1]);
    await click(button('Follow up…'));
    expect(api.ticketCreate).toHaveBeenCalledWith('w1', 'Follow up on T-41: Resizing feels smooth', 'saw Resizing feels smooth', '', [], true);
    expect(opened).toEqual([55]);
    await click(button('Looks right'));
    expect(api.ticketProofLooked).toHaveBeenCalledWith('w1', 7, 1);
    expect(text()).toContain('Looked');
    expect(button('Looks right')).toBeUndefined();
  });

  it('a deleted picture says so', async () => {
    const { rows, click, api, text } = await setup(view());
    api.ticketProofPicture.mockRejectedValue(new Error('gone'));
    await click(rows()[0]);
    expect(text()).toContain('Picture deleted after 30 days');
  });
});
