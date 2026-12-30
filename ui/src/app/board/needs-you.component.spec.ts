import { TestBed } from '@angular/core/testing';
import { HmuxApi } from '../api.service';
import { NeedsYouComponent } from './needs-you.component';

const OPTIONS = [
  { name: 'Cards', line: 'Side by side.', picture: 'a.png' },
  { name: 'List', line: 'One row each.', picture: 'b.png' },
];

async function setup(inputs: Record<string, unknown>) {
  const ticketAskPicture = vi.fn((_w: string, _id: number, f: string) => Promise.resolve(`data:image/png;base64,${f}`));
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { ticketAskPicture } }] });
  const fixture = TestBed.createComponent(NeedsYouComponent);
  const ref = fixture.componentRef;
  for (const [k, v] of Object.entries({ question: 'Which?', source: { workspaceId: 'w', id: 1 }, ...inputs })) ref.setInput(k, v);
  const answers: string[] = [];
  const opened: number[] = [];
  fixture.componentInstance.answer.subscribe((a) => answers.push(a));
  fixture.componentInstance.open.subscribe(() => opened.push(1));
  const settle = async () => {
    fixture.detectChanges();
    await fixture.whenStable();
    fixture.detectChanges();
  };
  await settle();
  const el = fixture.nativeElement as HTMLElement;
  const all = (s: string) => Array.from(el.querySelectorAll<HTMLElement>(s));
  return { el, all, settle, answers, opened, ticketAskPicture };
}

describe('NeedsYouComponent', () => {
  it('shows every picture with one click to pick', async () => {
    const t = await setup({ options: OPTIONS });
    expect(t.all('.hmx-ask-pic img').map((i) => i.getAttribute('src'))).toEqual(['data:image/png;base64,a.png', 'data:image/png;base64,b.png']);
    expect(t.ticketAskPicture).toHaveBeenCalledWith('w', 1, 'a.png');
    t.all('.hmx-ask-option .pick')[1].click();
    expect(t.answers).toEqual(['List']);
  });

  it('opens a picture full size, steps through them and closes on Esc', async () => {
    const t = await setup({ options: OPTIONS });
    t.all('.hmx-ask-pic')[0].click();
    await t.settle();
    const name = () => t.all('.hmx-ask-full .name')[0]?.textContent;
    const key = async (k: string) => {
      t.all('.hmx-ask-full .hmx-modal')[0].dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));
      await t.settle();
    };
    expect(name()).toBe('Cards');
    await key('ArrowLeft');
    expect(name()).toBe('List');
    await key('Escape');
    expect(t.all('.hmx-ask-full')).toEqual([]);
  });

  it('gives a file without pictures a main button', async () => {
    const t = await setup({ file: 'docs/mock.html' });
    const open = t.all('.hmx-ask-file .btn.primary')[0];
    expect(open.textContent).toContain('Open file');
    open.click();
    expect(t.opened).toEqual([1]);
    expect(t.ticketAskPicture).not.toHaveBeenCalled();
  });

  it('keeps a plain question as it was', async () => {
    const t = await setup({});
    expect(t.all('.hmx-ask-options, .hmx-ask-file')).toEqual([]);
    expect(t.all('.btn').map((b) => b.textContent!.trim())).toEqual(['Answer']);
  });
});

describe('NeedsYouComponent must ask', () => {
  it('says Must ask and why', async () => {
    const t = await setup({ mustAsk: 'Interrupts you' });
    expect(t.el.querySelector('.lbl')!.textContent!.trim()).toBe('Must ask Interrupts you');
  });

  it('says Needs you without a reason', async () => {
    const t = await setup({});
    expect(t.el.querySelector('.lbl')!.textContent!.trim()).toBe('Needs you');
  });
});
