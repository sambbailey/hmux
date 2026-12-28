import { TestBed } from '@angular/core/testing';
import { HmuxApi } from '../api.service';
import { ChatDrafts } from '../chat-pane.component';
import { VoiceService } from '../voice.service';
import { FakeVoiceApi, fakeVoice } from '../voice.testing';
import { PlanBoxComponent } from './plan-box.component';

type Drop = (e: { type: string; paths: string[] }) => void;

describe('PlanBoxComponent', () => {
  function setup(inputs: Record<string, unknown> = {}, voice?: VoiceService) {
    let drop: Drop = () => {};
    const api = {
      onFileDrop: vi.fn(async (cb: Drop) => ((drop = cb), () => {})),
      imagePreview: vi.fn(async () => ''),
      pickImages: vi.fn(async () => ['/picked.png']),
    };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }, ...(voice ? [{ provide: VoiceService, useValue: voice }] : [])] });
    const make = () => {
      const f = TestBed.createComponent(PlanBoxComponent);
      for (const [k, v] of Object.entries({ ownerKey: 'w:new:0', hasTitle: false, busy: false, line: null, ...inputs })) f.componentRef.setInput(k, v);
      const plan = vi.fn();
      const retry = vi.fn();
      const text = vi.fn();
      f.componentInstance.plan.subscribe(plan);
      f.componentInstance.retry.subscribe(retry);
      f.componentInstance.hasTextChange.subscribe(text);
      f.detectChanges();
      const el = f.nativeElement as HTMLElement;
      return { f, el, plan, retry, text, box: el.querySelector('textarea') as HTMLTextAreaElement, go: el.querySelector('button.plan') as HTMLButtonElement };
    };
    return { ...make(), make, api, drop: (paths: string[]) => drop({ type: 'drop', paths }) };
  }
  const type = (box: HTMLTextAreaElement, text: string) => {
    box.value = text;
    box.dispatchEvent(new Event('input'));
  };
  const enter = (box: HTMLElement, over: KeyboardEventInit = {}) => {
    const e = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true, ...over });
    box.dispatchEvent(e);
    return e;
  };

  it('plans once there is a message or a title', () => {
    const { f, go, box } = setup();
    expect(go.textContent?.trim()).toBe('Plan with Claude');
    expect(go.disabled).toBe(true);
    type(box, 'an idea');
    f.detectChanges();
    expect(go.disabled).toBe(false);
    type(box, ' ');
    f.componentRef.setInput('hasTitle', true);
    f.detectChanges();
    expect(go.disabled).toBe(false);
  });

  it('↵ plans once, even pressed twice while it opens', () => {
    const { f, box, plan } = setup();
    type(box, ' an idea ');
    enter(box);
    f.componentRef.setInput('busy', true);
    f.detectChanges();
    enter(box);
    expect(plan).toHaveBeenCalledExactlyOnceWith({ message: 'an idea', files: [] });
  });

  it('↵ with nothing to plan does nothing', () => {
    const { box, plan } = setup();
    expect(enter(box).defaultPrevented).toBe(true);
    expect(plan).not.toHaveBeenCalled();
  });

  it('⇧↵ and a ↵ that confirms a word are left alone', () => {
    const { box, plan } = setup();
    type(box, 'an idea');
    expect(enter(box, { shiftKey: true }).defaultPrevented).toBe(false);
    expect(enter(box, { isComposing: true }).defaultPrevented).toBe(false);
    expect(plan).not.toHaveBeenCalled();
  });

  it('⌘↵ with unsent text neither plans nor reaches the page', () => {
    const { el, box, plan } = setup();
    const page = vi.fn();
    el.parentElement?.addEventListener('keydown', page);
    type(box, 'an idea');
    enter(box, { metaKey: true });
    expect(plan).not.toHaveBeenCalled();
    expect(page).not.toHaveBeenCalled();
    type(box, '');
    enter(box, { metaKey: true });
    expect(plan).not.toHaveBeenCalled();
    expect(page).toHaveBeenCalledTimes(1);
  });

  it('asks for anything to add once the page has a title', () => {
    const { f, box } = setup();
    expect(box.placeholder).toBe('Or describe it to Claude');
    f.componentRef.setInput('hasTitle', true);
    f.detectChanges();
    expect(box.placeholder).toBe('Add anything Claude should know');
  });

  it('keeps an unsent message when it goes away and comes back', () => {
    const { f, box, make, text } = setup();
    type(box, 'half an idea');
    f.detectChanges();
    expect(text).toHaveBeenLastCalledWith(true);
    f.destroy();
    expect(make().box.value).toBe('half an idea');
  });

  it('shows the message again when it is given back', () => {
    const { f, box } = setup();
    TestBed.inject(ChatDrafts).set('w:new:0', 'from the page');
    f.componentInstance.reload();
    f.detectChanges();
    expect(box.value).toBe('from the page');
  });

  it('says what went wrong, with Try again', () => {
    const { el, retry } = setup({ line: { text: 'Claude couldn’t start. Your ticket is saved.', retry: true } });
    expect(el.querySelector('.hmx-dockline')?.textContent).toContain('Claude couldn’t start. Your ticket is saved.');
    [...el.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Try again')!.click();
    expect(retry).toHaveBeenCalled();
  });

  it('picked and dropped images go with the message, other files by path in the text', async () => {
    const { f, el, box, plan, drop } = setup();
    (el.querySelector('button[aria-label="Add screenshot"]') as HTMLButtonElement).click();
    await f.whenStable();
    drop(['/a.png', '/notes.txt']);
    f.detectChanges();
    expect(box.value).toContain('/notes.txt');
    enter(box);
    expect(plan.mock.calls[0][0].files).toEqual(['/picked.png', '/a.png']);
  });

  describe('voice', () => {
    const hold = (ta: HTMLElement) => ta.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', code: 'Space', altKey: true, bubbles: true, cancelable: true }));
    const release = (ta: HTMLElement) => ta.dispatchEvent(new KeyboardEvent('keyup', { key: ' ', code: 'Space', bubbles: true }));
    let v: { api: FakeVoiceApi; voice: VoiceService };

    beforeEach(async () => {
      v = await fakeVoice();
    });

    it('holding opt-space streams words in at the caret; release stops', async () => {
      const { f, el, box } = setup({}, v.voice);
      expect(el.querySelector('hmx-voice-pill button[aria-label="Dictate"]')).not.toBeNull();
      type(box, 'Invite users:');
      box.setSelectionRange(13, 13);
      hold(box);
      await f.whenStable();
      v.api.emit({ t: 'text', settled: 'send a link', volatile: 'to set' });
      f.detectChanges();
      expect(box.value).toBe('Invite users: send a link to set');
      release(box);
      expect(v.api.calls).toEqual(['start', 'stop']);
      v.api.emit({ t: 'text', settled: 'send a link to set a password', volatile: '' });
      v.api.emit({ t: 'ended' });
      f.detectChanges();
      expect(box.value).toBe('Invite users: send a link to set a password');
    });

    it('Esc takes the words back out and goes no further', async () => {
      const { f, el, box } = setup({}, v.voice);
      const page = vi.fn();
      el.parentElement?.addEventListener('keydown', page);
      type(box, 'Fix it');
      hold(box);
      await f.whenStable();
      v.api.emit({ t: 'text', settled: 'oops', volatile: '' });
      f.detectChanges();
      page.mockClear();
      box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      v.api.emit({ t: 'ended' });
      f.detectChanges();
      expect(box.value).toBe('Fix it');
      expect(page).not.toHaveBeenCalled();
    });

    it('↵ while dictating stops and plans with the words so far', async () => {
      const { f, box, plan } = setup({}, v.voice);
      hold(box);
      await f.whenStable();
      v.api.emit({ t: 'text', settled: 'add a rescan button', volatile: '' });
      f.detectChanges();
      enter(box);
      expect(v.api.calls).toContain('stop');
      expect(plan).toHaveBeenCalledExactlyOnceWith({ message: 'add a rescan button', files: [] });
    });
  });
});
