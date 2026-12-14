import { TestBed } from '@angular/core/testing';
import { GitStripComponent } from './git-strip.component';
import { GitViewService, NOTE_MS } from './git-view.service';

function setup() {
  const fixture = TestBed.createComponent(GitStripComponent);
  const svc = TestBed.inject(GitViewService);
  fixture.detectChanges();
  const el = fixture.nativeElement as HTMLElement;
  const text = () => el.textContent!.trim();
  const flush = () => fixture.detectChanges();
  return { fixture, svc, el, text, flush };
}

describe('GitStripComponent', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('say shows the text and clears after 8 s', () => {
    const { svc, text, flush, el } = setup();
    svc.say('Pulled 2 commits.');
    flush();
    expect(text()).toContain('Pulled 2 commits.');
    expect(el.querySelector('[role="status"]')).not.toBeNull();
    vi.advanceTimersByTime(NOTE_MS - 1);
    flush();
    expect(text()).toContain('Pulled 2 commits.');
    vi.advanceTimersByTime(1);
    flush();
    expect(text()).toBe('');
    expect(svc.note()).toBeNull();
  });

  it('fail stays until dismissed via ×', () => {
    const { svc, text, flush, el } = setup();
    svc.fail('rejected: non-fast-forward\nhint: pull first');
    flush();
    vi.advanceTimersByTime(60_000);
    flush();
    expect(el.querySelector('[role="alert"]')).not.toBeNull();
    expect(text()).toContain('rejected');
    expect(el.querySelector('.msg')!.getAttribute('title')).toContain('hint: pull first');
    (el.querySelector('button.x') as HTMLButtonElement).click();
    flush();
    expect(svc.note()).toBeNull();
    expect(el.querySelector('[role="alert"]')).toBeNull();
  });

  it('a stale timer does not clear a newer note', () => {
    const { svc, text, flush } = setup();
    svc.say('A');
    vi.advanceTimersByTime(5000);
    svc.say('B');
    vi.advanceTimersByTime(4000);
    flush();
    expect(text()).toContain('B');
  });

  it('the action button runs and clears the note', () => {
    const { svc, el, flush } = setup();
    const run = vi.fn();
    svc.say('Deleted x.', { label: 'Undo', run });
    flush();
    (el.querySelector('button.act') as HTMLButtonElement).click();
    flush();
    expect(run).toHaveBeenCalledTimes(1);
    expect(svc.note()).toBeNull();
  });

  it('keeps its row when empty so nothing shifts', () => {
    const { svc, el, flush } = setup();
    expect(el.querySelector('.strip')).not.toBeNull();
    svc.say('x');
    flush();
    svc.dismiss();
    flush();
    expect(el.querySelector('.strip')).not.toBeNull();
  });

  it('a sticky note outlives NOTE_MS until dismissed', () => {
    const { svc, text, flush } = setup();
    svc.say('Undid abc. Redo?', undefined, true);
    vi.advanceTimersByTime(NOTE_MS * 5);
    flush();
    expect(text()).toContain('Undid abc.');
  });

  it('hide clears the note', () => {
    const { svc } = setup();
    svc.fail('boom');
    svc.hide();
    expect(svc.note()).toBeNull();
  });
});
