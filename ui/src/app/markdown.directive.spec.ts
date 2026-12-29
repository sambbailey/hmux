import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { PaneClipboard } from './clipboard';
import { renderMarkdown } from './markdown';
import { COPIED_MS, MarkdownDirective } from './markdown.directive';

@Component({ imports: [MarkdownDirective], template: `<div class="md" [hmxMarkdown]="html()"></div>` })
class Host {
  readonly html = signal('');
}

function setup(markdown: string, writeText = vi.fn(async (_: string) => {})) {
  TestBed.configureTestingModule({ providers: [{ provide: PaneClipboard, useValue: { writeText } }] });
  const f = TestBed.createComponent(Host);
  const set = (text: string) => {
    f.componentInstance.html.set(renderMarkdown(text));
    f.detectChanges();
  };
  set(markdown);
  const el = f.nativeElement as HTMLElement;
  return { el, set, writeText, buttons: () => Array.from(el.querySelectorAll<HTMLButtonElement>('.md-copy')) };
}

const TWO = 'Run:\n\n```bash\ngit pull && make\n```\n\nThen:\n\n```\na < b\nc\n```';

describe('MarkdownDirective', () => {
  afterEach(() => vi.useRealTimers());

  it('gives each code block its own copy button, and inline code none', async () => {
    const { buttons, writeText } = setup(TWO + '\n\nand `inline`');
    expect(buttons().map((b) => b.getAttribute('aria-label'))).toEqual(['Copy', 'Copy']);
    buttons()[0].click();
    buttons()[1].click();
    expect(writeText.mock.calls).toEqual([['git pull && make'], ['a < b\nc']]);
  });

  it('shows a tick for a moment once copied', async () => {
    vi.useFakeTimers();
    const { buttons } = setup(TWO);
    buttons()[0].click();
    await vi.advanceTimersByTimeAsync(0);
    expect(buttons().map((b) => b.title)).toEqual(['Copied', 'Copy']);
    await vi.advanceTimersByTimeAsync(COPIED_MS);
    expect(buttons()[0].title).toBe('Copy');
  });

  it('shows no tick when the copy failed', async () => {
    vi.useFakeTimers();
    const { buttons } = setup(TWO, vi.fn(async () => Promise.reject(new Error('no'))));
    buttons()[0].click();
    await vi.advanceTimersByTimeAsync(0);
    expect(buttons()[0].title).toBe('Copy');
  });

  it('keeps the button and copies the longer text as a block streams in', () => {
    const { buttons, set, writeText } = setup('```\nnpm');
    const first = buttons()[0];
    set('```\nnpm ci\n```\n\nDone.');
    expect(buttons()).toEqual([first]);
    first.click();
    expect(writeText).toHaveBeenCalledWith('npm ci');
  });

  it('adds no text of its own, so find still lines up', () => {
    const { el } = setup(TWO);
    const plain = document.createElement('template');
    plain.innerHTML = renderMarkdown(TWO);
    expect(el.querySelector('.md')!.textContent).toBe(plain.content.textContent);
  });

  it('still sanitizes what it shows', () => {
    TestBed.configureTestingModule({});
    const f = TestBed.createComponent(Host);
    f.componentInstance.html.set('<img src="x" onerror="alert(1)">');
    f.detectChanges();
    expect((f.nativeElement as HTMLElement).querySelector('img')!.hasAttribute('onerror')).toBe(false);
  });
});
