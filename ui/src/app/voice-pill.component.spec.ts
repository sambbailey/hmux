import { TestBed } from '@angular/core/testing';
import { VoicePillComponent } from './voice-pill.component';
import { VoiceService } from './voice.service';
import { fakeVoice } from './voice.testing';

async function setup(supported = true) {
  const { api, voice, win } = await fakeVoice(supported);
  TestBed.configureTestingModule({ providers: [{ provide: VoiceService, useValue: voice }] });
  const f = TestBed.createComponent(VoicePillComponent);
  f.componentRef.setInput('agentId', 'a1');
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  return { f, el, api, voice, win, pill: () => el.querySelector<HTMLButtonElement>('button.hmx-pill') };
}

describe('VoicePillComponent', () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ['setTimeout', 'setInterval', 'Date'] }));
  afterEach(() => vi.useRealTimers());

  it('is hidden where dictation is unsupported', async () => {
    const { pill } = await setup(false);
    expect(pill()).toBeNull();
  });

  it('rests as a mic pill naming the hotkey', async () => {
    const { pill } = await setup();
    expect(pill()!.title).toBe('Dictate (hold ⌥Space)');
    expect(pill()!.classList).not.toContain('rec');
  });

  it('click starts, click again stops', async () => {
    const { f, api, voice, pill } = await setup();
    pill()!.click();
    await Promise.resolve();
    f.detectChanges();
    expect(voice.ownerId()).toBe('a1');
    expect(pill()!.classList).toContain('rec');
    pill()!.click();
    expect(api.calls).toEqual(['start', 'stop']);
  });

  it('clicked on, it keeps recording when hmux loses focus', async () => {
    const { voice, win, pill } = await setup();
    pill()!.click();
    await Promise.resolve();
    win.dispatchEvent(new Event('blur'));
    expect(voice.phase()).toBe('recording');
  });

  it('shows a mono timer while recording', async () => {
    const { f, voice, el } = await setup();
    await voice.start('a1');
    vi.advanceTimersByTime(4000);
    f.detectChanges();
    expect(el.querySelector('.mono')!.textContent!.trim()).toBe('0:04');
  });

  it('another tab recording leaves this pill at rest', async () => {
    const { f, voice, pill } = await setup();
    await voice.start('a2');
    f.detectChanges();
    expect(pill()!.classList).not.toContain('rec');
  });

  it('shows Mic blocked after a denial', async () => {
    const { f, api, voice, pill } = await setup();
    await voice.start('a1');
    api.emit({ t: 'error', code: 'denied', msg: 'no' });
    api.emit({ t: 'ended' });
    f.detectChanges();
    expect(pill()!.textContent).toContain('Mic blocked');
    expect(pill()!.title).toContain('System Settings');
  });
});
