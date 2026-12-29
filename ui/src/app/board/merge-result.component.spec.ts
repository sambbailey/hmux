import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, MergeViewDto } from '../api.service';
import { MergeResultComponent } from './merge-result.component';

const VIEW: MergeViewDto = {
  id: 7, with: 'local_edits', status: 'waiting_owner', level: 8, report: 'What clashed: styles.css',
  files: [{ path: 'ui/src/styles.css', diff: '@@ -1 +1 @@\n-a\n+b\n' }], waiting: true, canUndo: false, endedMs: 1,
};

async function setup(view: MergeViewDto | null) {
  const api = {
    ticketMergeGet: vi.fn(async () => view),
    ticketMergeAccept: vi.fn(async () => {}),
    ticketMergeSendBack: vi.fn(async () => {}),
    ticketMergeUndo: vi.fn(async () => {}),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(MergeResultComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('ticketId', 9);
  f.componentRef.setInput('version', 1);
  document.body.appendChild(f.nativeElement);
  const settle = async () => {
    f.detectChanges();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  await settle();
  const el = f.nativeElement as HTMLElement;
  const button = (label: string) => [...el.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent!.trim() === label);
  return { el, api, settle, button };
}

describe('MergeResultComponent', () => {
  afterEach(() => (document.body.innerHTML = ''));

  it('shows nothing without a merger result', async () => {
    const { el } = await setup(null);
    expect(el.textContent!.trim()).toBe('');
  });

  it('shows the report and the diff, and applies or sends back', async () => {
    const { el, api, settle, button } = await setup(VIEW);
    expect(el.textContent).toContain('Merger · level 8 · waiting for you');
    expect(el.textContent).toContain('What clashed: styles.css');
    expect(el.textContent).toContain('ui/src/styles.css');
    expect([...el.querySelectorAll('.add, .del')].map((n) => n.textContent)).toEqual(['-a', '+b']);
    expect(button('Undo')).toBeUndefined();
    expect(button('Send back')!.disabled).toBe(true);
    button('Apply')!.click();
    await settle();
    expect(api.ticketMergeAccept).toHaveBeenCalledWith('w1', 9);
    const note = el.querySelector<HTMLInputElement>('input')!;
    note.value = 'keep mine';
    note.dispatchEvent(new Event('input'));
    await settle();
    button('Send back')!.click();
    await settle();
    expect(api.ticketMergeSendBack).toHaveBeenCalledWith('w1', 9, 'keep mine');
  });

  it('asks before undoing', async () => {
    const { el, api, settle, button } = await setup({ ...VIEW, status: 'applied', waiting: false, canUndo: true });
    expect(button('Apply')).toBeUndefined();
    button('Undo')!.click();
    await settle();
    expect(api.ticketMergeUndo).not.toHaveBeenCalled();
    expect(el.textContent).toContain('Your version comes back. The ticket’s change to these files will show as removed until you add it again.');
    el.querySelector<HTMLButtonElement>('hmx-confirm-dialog .danger')!.click();
    await settle();
    expect(api.ticketMergeUndo).toHaveBeenCalledWith('w1', 7);
  });

  it('says why an action was refused', async () => {
    const { el, api, settle, button } = await setup(VIEW);
    api.ticketMergeAccept.mockRejectedValueOnce(new Error('Nothing is waiting to be applied.'));
    button('Apply')!.click();
    await settle();
    expect(el.querySelector('[role="alert"]')!.textContent).toContain('Nothing is waiting');
  });
});
