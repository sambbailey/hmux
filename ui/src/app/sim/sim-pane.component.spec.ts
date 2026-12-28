import { ComponentFixture, TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, SimDeviceDto, WorkspaceDto } from '../api.service';
import { PaneClipboard } from '../clipboard';
import { WorkspaceStore } from '../workspace-store';
import { SimPaneComponent } from './sim-pane.component';
import { SimStore } from './sim-store';
import { SimEvent, SimMsg } from './sim-wire';

class FakeDecoder {
  static last: FakeDecoder;
  state = 'configured';
  constructor(readonly cb: { output: (f: object) => void; error: (e: Error) => void }) {
    FakeDecoder.last = this;
  }
  configure() {}
  decode() {
    this.cb.output({ displayWidth: 402, displayHeight: 874, close: () => {} });
  }
  close() {
    this.state = 'closed';
  }
}
class FakeRO {
  static all: FakeRO[] = [];
  constructor(readonly cb: () => void) {
    FakeRO.all.push(this);
  }
  observe() {}
  disconnect() {}
}
interface Stream {
  udid: string;
  max: number;
  on: (m: SimMsg) => void;
  sent: SimEvent[];
  sizes: number[];
  closed: boolean;
}

const device = (o: Partial<SimDeviceDto> = {}): SimDeviceDto => ({ udid: 'U1', name: 'iPhone 17', os: 'iOS 26.5', tablet: false, state: 'on', touch: 'works', bootError: null, ...o });
const info = (o: object = {}): SimMsg => ({ kind: 'info', name: 'iPhone 17', os: '26.5', width: 402, height: 874, codec: 'avc1.640028', description: new Uint8Array([1]), orientation: 0, input: true, ...o });
const picture: SimMsg = { kind: 'frame', key: true, timeUs: 0, data: new Uint8Array([1]) };
const ws = (o: Partial<WorkspaceDto> = {}): WorkspaceDto => ({ id: 'w1', name: 'today-app', path: '/x', agents: [], groups: [], sims: [{ id: 'sim-1', udid: 'U1', name: 'iPhone 17' }, { id: 'sim-2', udid: 'U2', name: 'iPhone SE' }], ...o });

describe('SimPaneComponent', () => {
  let streams: Stream[];
  let devices: SimDeviceDto[];
  let list: (d: SimDeviceDto[]) => void;
  let api: Record<string, ReturnType<typeof vi.fn>>;
  let f: ComponentFixture<SimPaneComponent>;
  let el: HTMLElement;
  let size: { w: number; h: number };
  let touch: (t: object) => void;
  let unlisten: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('VideoDecoder', FakeDecoder);
    vi.stubGlobal('EncodedVideoChunk', class {});
    vi.stubGlobal('ResizeObserver', FakeRO);
    vi.stubGlobal('devicePixelRatio', 2);
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ drawImage: () => {} } as never);
    HTMLElement.prototype.setPointerCapture = () => {};
    FakeRO.all = [];
    streams = [];
    devices = [device(), device({ udid: 'U2', name: 'iPhone SE', state: 'off', touch: null }), device({ udid: 'U3', name: 'iPad', state: 'off', touch: null, tablet: true })];
    size = { w: 500, h: 600 };
  });
  afterEach(() => {
    f?.destroy();
    f?.nativeElement.remove();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  const cd = async () => {
    f.detectChanges();
    await vi.advanceTimersByTimeAsync(0);
    f.detectChanges();
  };
  async function start(o: { workspace?: Partial<WorkspaceDto>; focused?: boolean; touches?: Promise<unknown> } = {}) {
    api = {
      openSim: vi.fn((udid: string, max: number, on: Stream['on']) => {
        const s: Stream = { udid, max, on, sent: [], sizes: [], closed: false };
        streams.push(s);
        return { input: (e: SimEvent) => s.sent.push(e), size: (n: number) => s.sizes.push(n), close: () => (s.closed = true) };
      }),
      setFocusedAgent: vi.fn(async () => {}),
      bootSimulator: vi.fn(async () => {}),
      shutdownSimulator: vi.fn(async () => {}),
      repairSimulator: vi.fn(async () => {}),
      switchSimulator: vi.fn(async () => {}),
      setSimulatorChoice: vi.fn(async () => {}),
      simulatorScreenshot: vi.fn(async () => '/d/x.png'),
      listSimulators: vi.fn(async () => ({ available: true, reason: null, devices })),
      takeOverSimulator: vi.fn(async () => {}),
      handBackSimulator: vi.fn(async () => {}),
      onSimulatorTouch: vi.fn((cb: typeof touch) => ((touch = cb), o.touches ?? Promise.resolve(unlisten))),
    };
    unlisten = vi.fn();
    TestBed.configureTestingModule({
      providers: [
        { provide: HmuxApi, useValue: { ...api, onSimulatorsChanged: async (cb: (l: unknown) => void) => ((list = (d) => cb({ available: true, reason: null, devices: d })), () => {}) } },
        { provide: PaneClipboard, useValue: { readText: async () => 'from the clipboard' } },
      ],
    });
    TestBed.inject(WorkspaceStore).workspaces.set([ws(o.workspace)]);
    const store = TestBed.inject(SimStore);
    await store.start();
    await store.refresh();
    f = TestBed.createComponent(SimPaneComponent);
    el = f.nativeElement;
    document.body.appendChild(el);
    f.componentRef.setInput('tab', { id: 'sim-1', kind: 'simulator', udid: 'U1', name: 'iPhone 17' });
    f.componentRef.setInput('focused', o.focused ?? false);
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(() => size.w);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(() => size.h);
    await cd();
  }
  async function live(o: object = {}) {
    await start();
    s().on(info(o));
    s().on(picture);
    await cd();
  }
  const s = () => streams.at(-1)!;
  const stage = () => el.querySelector<HTMLElement>('.stage')!;
  const keys = () => el.querySelector<HTMLTextAreaElement>('.stage textarea')!;
  const text = () => el.textContent!.replace(/\s+/g, ' ');
  const button = (label: string) => Array.from(el.querySelectorAll('button')).find((b) => (b.getAttribute('aria-label') ?? b.textContent!.trim()) === label);
  const click = async (label: string) => {
    button(label)!.click();
    await cd();
  };
  const resized = async () => {
    FakeRO.all.forEach((r) => r.cb());
    await cd();
  };
  /** The glass is drawn at 100,50, 200×400. */
  const glass = (r = { left: 100, top: 50, width: 200, height: 400 }) => {
    const g = el.querySelector<HTMLElement>('.glass')!;
    g.getBoundingClientRect = () => ({ ...r, right: r.left + r.width, bottom: r.top + r.height }) as DOMRect;
    return g;
  };
  const point = (g: Element, type: string, clientX: number, clientY: number) => g.dispatchEvent(new MouseEvent(type, { clientX, clientY, button: 0, bubbles: true, cancelable: true }));

  describe('the stream', () => {
    it('opens_at_the_size_it_is_drawn_and_follows_it_once_quiet', async () => {
      await start();
      expect([s().udid, s().max]).toEqual(['U1', 1200]);
      s().on(info());
      s().on(picture);
      size = { w: 500, h: 400 };
      await resized();
      await vi.advanceTimersByTimeAsync(200);
      size = { w: 500, h: 300 };
      await resized();
      await vi.advanceTimersByTimeAsync(249);
      expect(s().sizes).toEqual([]);
      await vi.advanceTimersByTimeAsync(1);
      expect(s().sizes).toEqual([600]);
      size = { w: 5000, h: 3000 };
      await resized();
      await vi.advanceTimersByTimeAsync(250);
      expect(s().sizes).toEqual([600, 1400]);
    });

    it('closes_when_covered_or_the_window_is_hidden_and_opens_when_shown', async () => {
      await live();
      f.componentRef.setInput('covered', true);
      await cd();
      expect(streams[0].closed).toBe(true);
      f.componentRef.setInput('covered', false);
      await cd();
      expect(streams.length).toBe(2);
      const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
      document.dispatchEvent(new Event('visibilitychange'));
      await cd();
      expect(streams[1].closed).toBe(true);
      hidden.mockReturnValue(false);
      document.dispatchEvent(new Event('visibilitychange'));
      await cd();
      expect(streams.length).toBe(3);
      f.destroy();
      expect(streams[2].closed).toBe(true);
      expect(streams[2].sent).toEqual([{ t: 'letgo' }]);
    });

    it('another_device_in_the_tab_is_another_stream', async () => {
      await live();
      list([device({ state: 'off' }), device({ udid: 'U2', name: 'iPhone SE' })]);
      f.componentRef.setInput('tab', { id: 'sim-1', kind: 'simulator', udid: 'U2', name: 'iPhone SE' });
      await cd();
      expect(streams[0].closed).toBe(true);
      expect(s().udid).toBe('U2');
    });
  });

  describe('input', () => {
    it('a_click_gives_it_the_keyboard_and_every_key_goes_to_the_device', async () => {
      await live();
      const g = glass();
      point(g, 'pointerdown', 200, 250);
      point(g, 'pointerup', 200, 250);
      expect(document.activeElement).toBe(keys());
      s().sent.length = 0;
      for (const key of ['Escape', 'a']) keys().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
      keys().dispatchEvent(new KeyboardEvent('keyup', { key: 'Escape', bubbles: true }));
      expect(s().sent).toEqual([{ t: 'key', usage: 41, down: true }, { t: 'text', s: 'a' }, { t: 'key', usage: 41, down: false }]);
    });

    const keyboard = (type: 'keydown' | 'keyup', key: string, o: KeyboardEventInit = {}) => keys().dispatchEvent(new KeyboardEvent(type, { key, bubbles: true, cancelable: true, ...o }));

    it('a_release_whose_press_was_elsewhere_is_not_sent', async () => {
      await live();
      // Tabbing into the picture.
      keyboard('keyup', 'Tab', { code: 'Tab' });
      expect(s().sent).toEqual([]);
      keyboard('keydown', 'Tab', { code: 'Tab' });
      keyboard('keyup', 'Tab', { code: 'Tab' });
      keyboard('keyup', 'Tab', { code: 'Tab' });
      expect(s().sent).toEqual([{ t: 'key', usage: 43, down: true }, { t: 'key', usage: 43, down: false }]);
    });

    it('a_release_is_of_the_key_pressed_whatever_it_reads_by_then', async () => {
      await live();
      keyboard('keydown', 'Enter', { code: 'Enter' });
      keyboard('keyup', 'Process', { code: 'Enter', keyCode: 229 });
      expect(s().sent).toEqual([{ t: 'key', usage: 40, down: true }, { t: 'key', usage: 40, down: false }]);
    });

    it('letting_go_forgets_the_held_keys', async () => {
      await live();
      keys().focus();
      keyboard('keydown', 'Enter', { code: 'Enter' });
      window.dispatchEvent(new Event('blur'));
      s().sent.length = 0;
      keyboard('keyup', 'Enter', { code: 'Enter' });
      expect(s().sent).toEqual([]);
    });

    it('another_device_in_the_tab_gets_no_release_of_the_old_ones_keys', async () => {
      await live();
      keyboard('keydown', 'Enter', { code: 'Enter' });
      f.componentRef.setInput('tab', { id: 'sim-1', kind: 'simulator', udid: 'U3', name: 'iPad' });
      list([devices[0], devices[1], device({ udid: 'U3', name: 'iPad', tablet: true })]);
      await cd();
      s().on(info());
      s().on(picture);
      await cd();
      expect(s().udid).toBe('U3');
      keyboard('keyup', 'Enter', { code: 'Enter' });
      expect(s().sent).toEqual([]);
    });

    it('command_v_pastes_the_clipboard_and_other_shortcuts_pass', async () => {
      await live();
      const press = (key: string) => {
        const e = new KeyboardEvent('keydown', { key, metaKey: true, bubbles: true, cancelable: true });
        keys().dispatchEvent(e);
        return e.defaultPrevented;
      };
      expect(press('v')).toBe(true);
      expect(press('k')).toBe(false);
      await cd();
      expect(s().sent).toEqual([{ t: 'paste', s: 'from the clipboard' }]);
    });

    it('composed_characters_and_picked_emoji_arrive_once_and_as_composed', async () => {
      await live();
      const press = (key: string, o: KeyboardEventInit = {}) => {
        const e = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...o });
        keys().dispatchEvent(e);
        return e.defaultPrevented;
      };
      const typed = (value: string, isComposing: boolean) => {
        keys().value = value;
        keys().dispatchEvent(new InputEvent('input', { bubbles: true, isComposing }));
      };
      // ^ then e.
      expect(press('Dead', { keyCode: 229 })).toBe(false);
      typed('^', true);
      expect(press('e', { isComposing: true, keyCode: 229 })).toBe(false);
      typed('ê', true);
      keys().dispatchEvent(new CompositionEvent('compositionend', { data: 'ê', bubbles: true }));
      // WebKit tells of the key that ended it after the end.
      expect(press('Enter', { keyCode: 229 })).toBe(false);
      expect(s().sent).toEqual([{ t: 'text', s: 'ê' }]);
      expect(keys().value).toBe('');
      typed('😀', false);
      expect(s().sent.at(-1)).toEqual({ t: 'text', s: '😀' });
      expect(s().sent.length).toBe(2);
    });

    it('tab_and_workspace_shortcuts_still_work_while_it_has_the_keyboard', async () => {
      await live();
      expect('appShortcuts' in keys().dataset).toBe(true);
    });

    it.each([
      [0, 0.25, 0.125],
      [90, 0.125, 0.75],
      [180, 0.75, 0.875],
      [270, 0.875, 0.25],
    ])('turned_%i_a_tap_lands_where_it_is_seen', async (orientation, x, y) => {
      await live({ orientation });
      point(glass(), 'pointerdown', 150, 100);
      expect(s().sent[0]).toEqual({ t: 'touch', phase: 'down', x, y });
    });

    it('a_click_beside_the_phone_sends_nothing', async () => {
      await live();
      glass();
      point(stage(), 'pointerdown', 20, 20);
      point(stage(), 'pointerup', 20, 20);
      expect(s().sent).toEqual([]);
    });

    it('moves_are_thinned_and_the_last_one_before_letting_go_is_sent', async () => {
      await live();
      const g = glass();
      point(g, 'pointerdown', 100, 50);
      for (let i = 1; i <= 4; i++) point(g, 'pointermove', 100 + i * 20, 50);
      expect(s().sent.length).toBe(1);
      await vi.advanceTimersByTimeAsync(16);
      point(g, 'pointermove', 220, 50);
      point(g, 'pointerup', 220, 50);
      expect(s().sent.map((e) => [(e as { phase: string }).phase, (e as { x: number }).x])).toEqual([['down', 0], ['move', 0.4], ['move', 0.6], ['up', 0.6]]);
      await vi.advanceTimersByTimeAsync(50);
      expect(s().sent.length).toBe(4);
    });

    it('lets_go_when_released_outside_or_the_window_or_pane_is_left', async () => {
      await live();
      const g = glass();
      point(g, 'pointerdown', 200, 250);
      point(g, 'pointerup', 900, 250);
      expect(s().sent.at(-1)).toEqual({ t: 'letgo' });
      point(g, 'pointerdown', 200, 250);
      window.dispatchEvent(new Event('blur'));
      expect(s().sent.at(-1)).toEqual({ t: 'letgo' });
      const n = s().sent.length;
      point(g, 'pointermove', 210, 260);
      expect(s().sent.length).toBe(n);
      keys().focus();
      keys().blur();
      expect(s().sent.at(-1)).toEqual({ t: 'letgo' });
    });

    it('the_wheel_drags_and_lifts_when_it_stops', async () => {
      await live();
      const g = glass();
      const wheel = (deltaY: number) => g.dispatchEvent(new WheelEvent('wheel', { deltaY, clientX: 200, clientY: 250, bubbles: true, cancelable: true }));
      wheel(1); // Too little to be a scroll: it would be a tap.
      await vi.advanceTimersByTimeAsync(100);
      expect(s().sent).toEqual([]);
      wheel(40);
      await vi.advanceTimersByTimeAsync(20);
      wheel(40);
      await vi.advanceTimersByTimeAsync(79);
      const sent = s().sent as { phase: string; y: number }[];
      expect(sent.map((e) => e.phase)).toEqual(['down', 'move', 'move']);
      expect(sent[2].y).toBeLessThan(sent[0].y - 0.15);
      await vi.advanceTimersByTimeAsync(1);
      expect(sent.at(-1)!.phase).toBe('up');
    });
  });

  describe('the status line', () => {
    it('home_and_rotate_go_to_the_device', async () => {
      await live();
      await click('Home');
      await click('Rotate');
      expect(s().sent).toEqual([{ t: 'home' }, { t: 'rotate' }]);
      expect(text()).toContain('iOS 26.5');
    });

    it('a_narrow_pane_has_them_in_its_menu', async () => {
      size = { w: 340, h: 600 };
      await live();
      expect(button('Home')).toBeUndefined();
      expect(text()).not.toContain('iOS 26.5');
      await click('More actions');
      const rows = Array.from(el.querySelectorAll('[role=menuitem]')).map((b) => b.textContent!.trim());
      expect(rows).toEqual(['Home', 'Screenshot', 'Rotate', 'Shut Down', 'Simulator settings…']);
      await click('Home');
      expect(s().sent).toEqual([{ t: 'home' }]);
      expect(el.querySelector('[role=menu]')).toBeNull();
    });

    it('its_menu_shuts_down_and_opens_the_settings', async () => {
      await live();
      const asked = vi.fn();
      TestBed.inject(SimStore).settings$.subscribe(asked);
      await click('More actions');
      expect(Array.from(el.querySelectorAll('[role=menuitem]')).map((b) => b.textContent!.trim())).toEqual(['Shut Down', 'Simulator settings…']);
      await click('Shut Down');
      expect(api['shutdownSimulator']).toHaveBeenCalledWith('U1');
      await click('More actions');
      await click('Simulator settings…');
      expect(asked).toHaveBeenCalledTimes(1);
    });

    it('a_screenshot_says_where_it_went_for_three_seconds', async () => {
      await live();
      await click('Screenshot');
      expect(text()).toContain('Saved to Desktop');
      await vi.advanceTimersByTimeAsync(3000);
      f.detectChanges();
      expect(text()).not.toContain('Saved to Desktop');
      api['simulatorScreenshot'].mockRejectedValueOnce('there is no Desktop folder');
      await click('Screenshot');
      expect(text()).toContain('there is no Desktop folder');
    });
  });

  describe('who is using it', () => {
    const agent = { by: 'agent' as const, agentId: 'c1', name: 'Fix login' };
    const owner = { ...agent, by: 'owner' as const };
    const inStatus = (label: string) => Array.from(el.querySelectorAll<HTMLButtonElement>('.status-line button')).find((b) => (b.getAttribute('aria-label') ?? b.textContent!.trim()) === label);
    const status = () => el.querySelector('.status-line')!.textContent!.replace(/\s+/g, ' ');
    const rows = () => Array.from(el.querySelectorAll('hmx-sim-more [role=menuitem]')).map((b) => b.textContent!.trim());
    const all = ['Home', 'Screenshot', 'Rotate', 'Shut Down', 'Simulator settings…'];

    it('an_agent_using_it_is_named_with_take_over', async () => {
      devices = [device({ user: agent })];
      await live();
      expect(status()).toContain('Fix login is using it');
      expect(status()).not.toContain('iOS 26.5');
      for (const label of ['Home', 'Screenshot', 'Rotate']) expect(inStatus(label)).toBeUndefined();
      glass();
      await click('Take over');
      expect(api['takeOverSimulator']).toHaveBeenCalledWith('U1');
      expect(s().sent).toEqual([]);
      await click('More actions');
      expect(rows()).toEqual(all);
      await click('Screenshot');
      expect(api['simulatorScreenshot']).toHaveBeenCalledWith('U1');
      // The pane's messages take the holder's place for a while.
      expect(status()).toContain('Saved to Desktop');
      await vi.advanceTimersByTimeAsync(3000);
      f.detectChanges();
      expect(status()).toContain('Fix login is using it');
    });

    it('the_name_is_text_and_a_failed_take_over_says_why', async () => {
      devices = [device({ user: { ...agent, name: '<b>x</b>' } })];
      await live();
      expect(status()).toContain('<b>x</b> is using it');
      expect(el.querySelector('.status-line b')).toBeNull();
      api['takeOverSimulator'].mockRejectedValueOnce('it was closed');
      await click('Take over');
      expect(status()).toContain('it was closed');
    });

    it('narrow, only take over stays', async () => {
      size = { w: 340, h: 600 };
      devices = [device({ user: agent })];
      await live();
      expect(status()).not.toContain('is using it');
      expect(inStatus('Take over')!.title).toBe('Fix login is using it');
    });

    it('narrow_and_held_the_messages_go_under_the_line', async () => {
      size = { w: 200, h: 600 };
      devices = [device({ user: agent })];
      await live();
      await click('More actions');
      await click('Screenshot');
      expect(el.querySelector('.status-line .said')).toBeNull();
      expect(el.querySelector('.said.under[role=status]')!.textContent).toBe('Saved to Desktop');
      // In the stage, so that it never covers the note and its Repair button above.
      expect(el.querySelector('.stage > .said.under')).toBeTruthy();
    });

    it('after_a_take_over_it_says_hand_back', async () => {
      devices = [device({ user: agent })];
      await live();
      const button = inStatus('Take over')!;
      list([device({ user: owner })]);
      await cd();
      // The same button, so the keyboard stays on it.
      expect(inStatus('Hand back')).toBe(button);
      expect(status()).not.toContain('is using it');
      expect(status()).not.toContain('iOS 26.5');
      expect(inStatus('Home')).toBeUndefined();
      await click('Hand back');
      expect(api['handBackSimulator']).toHaveBeenCalledWith('U1');
      await click('More actions');
      expect(rows()).toEqual(all);
    });

    it('after_hand_back_nobody_holds_it_and_the_focus_goes_to_the_picture', async () => {
      devices = [device({ user: owner })];
      await live();
      const button = inStatus('Hand back')!;
      button.focus();
      await click('Hand back');
      const sent = [...s().sent];
      list([device({ user: null })]);
      await cd();
      expect(status()).not.toMatch(/Take over|Hand back|is using it/);
      expect(status()).toContain('iOS 26.5');
      expect(document.activeElement).toBe(keys());
      // Focusing is not using it.
      expect(s().sent).toEqual(sent);
    });

    it('the_release_of_the_enter_that_handed_back_is_not_sent', async () => {
      devices = [device({ user: { by: 'owner', agentId: 'a1', name: 'Fix login' } })];
      await live();
      const button = inStatus('Hand back')!;
      button.focus();
      await click('Hand back');
      list([device()]);
      await cd();
      expect(document.activeElement).toBe(keys());
      s().sent.length = 0;
      keys().dispatchEvent(new KeyboardEvent('keyup', { key: 'Enter', code: 'Enter', bubbles: true }));
      expect(s().sent).toEqual([]);
    });

    it('a_hold_that_ends_takes_no_focus_from_elsewhere', async () => {
      devices = [device({ user: owner })];
      await live();
      const elsewhere = document.body.appendChild(document.createElement('input'));
      elsewhere.focus();
      list([device({ user: null })]);
      await cd();
      expect(document.activeElement).toBe(elsewhere);
      elsewhere.remove();
    });

    it.each([['null', { user: null }], ['absent', {}]])('nobody: as before, user %s', async (_, o) => {
      devices = [device(o)];
      await live();
      expect(status()).toContain('iOS 26.5');
      for (const label of ['Home', 'Screenshot', 'Rotate']) expect(inStatus(label)).toBeTruthy();
      expect(status()).not.toMatch(/Take over|Hand back|is using it/);
    });

    const dot = () => el.querySelector<HTMLElement>('.glass .tap');
    const tapped = async (t: object) => {
      touch({ udid: 'U1', to: null, ...t });
      await cd();
    };

    it('a_tap_by_an_agent_shows_a_dot', async () => {
      await live();
      await tapped({ from: { x: 0.25, y: 0.4 } });
      expect([dot()!.style.left, dot()!.style.top]).toEqual(['25%', '40%']);
      expect([dot()!.style.getPropertyValue('--to-x'), dot()!.style.getPropertyValue('--to-y')]).toEqual(['25%', '40%']);
      await vi.advanceTimersByTimeAsync(599);
      f.detectChanges();
      expect(dot()).toBeTruthy();
      await vi.advanceTimersByTimeAsync(1);
      f.detectChanges();
      expect(dot()).toBeNull();
    });

    it('a_swipe_moves_the_dot_and_each_touch_starts_a_new_one', async () => {
      await live();
      await tapped({ from: { x: 0.5, y: 0.75 }, to: { x: 0.5, y: 0.2 } });
      const first = dot()!;
      expect([first.style.top, first.style.getPropertyValue('--to-y')]).toEqual(['75%', '20%']);
      await vi.advanceTimersByTimeAsync(400);
      await tapped({ from: { x: 0.1, y: 0.1 } });
      expect(el.querySelectorAll('.tap').length).toBe(1);
      expect(dot()).not.toBe(first);
      await vi.advanceTimersByTimeAsync(400);
      f.detectChanges();
      expect(dot()).toBeTruthy();
    });

    it('switching_device_clears_the_dot', async () => {
      await live();
      await tapped({ from: { x: 0.5, y: 0.5 } });
      expect(dot()).toBeTruthy();
      f.componentRef.setInput('tab', { id: 'sim-1', kind: 'simulator', udid: 'U2', name: 'iPhone SE' });
      await cd();
      expect(dot()).toBeNull();
    });

    it('a_pane_gone_before_the_listener_is_there_still_removes_it', async () => {
      let listening: (off: unknown) => void = () => {};
      await start({ touches: new Promise((r) => (listening = r)) });
      f.destroy();
      expect(unlisten).not.toHaveBeenCalled();
      listening(unlisten);
      await vi.advanceTimersByTimeAsync(0);
      expect(unlisten).toHaveBeenCalledTimes(1);
    });

    it('none_for_another_device_and_the_listener_goes_with_the_pane', async () => {
      await live();
      await tapped({ udid: 'U2', from: { x: 0.5, y: 0.5 } });
      expect(dot()).toBeNull();
      expect(unlisten).not.toHaveBeenCalled();
      f.destroy();
      await vi.advanceTimersByTimeAsync(0);
      expect(unlisten).toHaveBeenCalledTimes(1);
    });
  });

  describe('when there is no picture', () => {
    it('off_offers_to_start_it', async () => {
      devices = [device({ state: 'off', touch: null })];
      await start();
      expect(streams).toEqual([]);
      expect(text()).toContain('No simulator running');
      await click('Start iPhone 17');
      expect(api['bootSimulator']).toHaveBeenCalledWith('U1');
      list([device({ state: 'starting', touch: null })]);
      await cd();
      expect(text()).toContain('Starting iPhone 17…');
      list([device({ state: 'off', touch: null, bootError: 'no space left' })]);
      await cd();
      expect(text()).toContain("Couldn't start iPhone 17");
      expect(text()).toContain('no space left');
      await click('Try again');
      expect(api['bootSimulator']).toHaveBeenCalledTimes(2);
    });

    it('shut_down_while_shown', async () => {
      await live();
      s().on({ kind: 'error', code: 'shutdown', message: 'off' });
      await cd();
      expect(text()).toContain('iPhone 17 was shut down');
      list([device({ state: 'off', touch: null })]);
      await cd();
      expect(text()).toContain('iPhone 17 was shut down');
      expect(streams[0].closed).toBe(true);
      await click('Start');
      expect(api['bootSimulator']).toHaveBeenCalledWith('U1');
      list([device()]);
      await cd();
      expect(streams.length).toBe(2);
    });

    it('a_deleted_one_offers_the_others', async () => {
      devices = [device({ udid: 'U2', name: 'iPhone SE', state: 'off' })];
      await start();
      expect(text()).toContain('iPhone 17 is not installed any more');
      await click('Choose another');
      expect(el.querySelector('hmx-sim-picker [role=menu]')).toBeTruthy();
    });

    it.each(['unsupported', 'ended'])('%s_says_why_and_can_be_tried_again', async (code) => {
      await live();
      s().on({ kind: 'error', code, message: 'SimDeviceIO is missing' });
      await cd();
      expect(text()).toContain("Can't show the simulator");
      expect(text()).toContain('This Xcode version may not be supported yet.');
      expect(text()).toContain('SimDeviceIO is missing');
      expect(streams[0].closed).toBe(true);
      await click('Try again');
      expect(streams.length).toBe(2);
    });

    it('no_picture_for_ten_seconds_is_an_error_but_a_still_screen_is_not', async () => {
      await start();
      s().on(info());
      await vi.advanceTimersByTimeAsync(9_999);
      f.detectChanges();
      expect(text()).not.toContain("Can't show");
      await vi.advanceTimersByTimeAsync(1);
      f.detectChanges();
      expect(text()).toContain("Can't show the simulator");
      // The server would give the next stream the same helper.
      expect(s().sent[0]).toEqual({ t: 'restart' });
      await click('Try again');
      s().on(info());
      s().on(picture);
      await vi.advanceTimersByTimeAsync(20_000);
      f.detectChanges();
      expect(text()).not.toContain("Can't show");
    });

    it('without_a_decoder_it_names_the_macos_it_needs', async () => {
      vi.stubGlobal('VideoDecoder', undefined);
      await start();
      expect(text()).toContain('Showing simulators needs macOS 13.3 or later');
      expect(streams).toEqual([]);
    });

    it('reconnecting_hides_the_old_picture_until_there_is_a_new_one', async () => {
      await live();
      s().on({ kind: 'error', code: 'reconnecting', message: '' });
      await cd();
      expect(text()).toContain('Reconnecting…');
      expect(el.querySelector('.phone.off')).toBeTruthy();
      await vi.advanceTimersByTimeAsync(20_000);
      f.detectChanges();
      expect(text()).toContain('Reconnecting…');
      expect(streams[0].closed).toBe(false);
      s().on(info());
      s().on(picture);
      await cd();
      expect(text()).not.toContain('Reconnecting…');
      expect(el.querySelector('.phone.off')).toBeNull();
    });
  });

  describe('when only taps fail', () => {
    it('the_picture_stays_and_a_line_says_so', async () => {
      await live({ input: false });
      expect(text()).toContain("Taps don't work with this Xcode");
      expect(el.querySelector('.phone.off')).toBeNull();
    });

    it('dead_touch_can_be_repaired', async () => {
      devices = [device({ touch: 'dead' })];
      await live();
      expect(text()).toContain("Taps don't work on this simulator. Repairing closes its open apps.");
      await click('Repair');
      expect(api['repairSimulator']).toHaveBeenCalledWith('U1');
      list([device()]);
      await cd();
      expect(button('Repair')).toBeUndefined();
    });
  });

  describe('the picker', () => {
    const rows = () => Array.from(el.querySelectorAll('hmx-sim-picker [role=menuitem]')).map((b) => b.textContent!.replace(/\s+/g, ' ').trim());
    const open = async () => {
      el.querySelector<HTMLElement>('hmx-sim-picker > button')!.click();
      await cd();
    };

    it('nothing_ticked_is_one_list_running_ones_first', async () => {
      devices = [device({ state: 'off' }), device({ udid: 'U3', name: 'iPad', tablet: true })];
      await start();
      await open();
      expect(rows()).toEqual(['iPad iOS 26.5', 'iPhone 17 iOS 26.5', 'Simulator settings…']);
      expect(el.querySelector('.add')).toBeNull();
    });

    it('the_workspaces_own_come_first_and_others_can_be_added', async () => {
      await start({ workspace: { simChoice: { allowed: [{ udid: 'U1', name: 'iPhone 17' }, { udid: 'gone', name: 'iPhone 11' }], first: 'U1', lastUsed: null } } });
      await open();
      expect(rows()).toEqual(['iPhone 17 iOS 26.5', 'iPhone SE iOS 26.5', 'iPad iOS 26.5', 'Simulator settings…']);
      expect(text()).toContain('Other simulators');
      const add = el.querySelectorAll<HTMLElement>('.add');
      expect(add.length).toBe(2);
      add[1].click();
      await cd();
      expect(api['setSimulatorChoice']).toHaveBeenCalledWith('w1', { allowed: [{ udid: 'U1', name: 'iPhone 17' }, { udid: 'gone', name: 'iPhone 11' }, { udid: 'U3', name: 'iPad' }], first: 'U1', lastUsed: null });
      expect(api['switchSimulator']).not.toHaveBeenCalled();
    });

    it('picking_switches_this_tab_or_shows_the_one_that_has_it', async () => {
      await start();
      const shown: string[] = [];
      TestBed.inject(SimStore).show$.subscribe((id) => shown.push(id));
      const pick = async (name: string) => {
        await open();
        Array.from(el.querySelectorAll<HTMLElement>('hmx-sim-picker [role=menuitem]')).find((r) => r.textContent!.includes(name))!.click();
        await cd();
      };
      await pick('iPad');
      expect(api['switchSimulator']).toHaveBeenCalledWith('sim-1', 'U3');
      await pick('iPhone SE');
      expect(shown).toEqual(['sim-2']);
      await pick('iPhone 17');
      expect(api['switchSimulator']).toHaveBeenCalledTimes(1);
      expect(el.querySelector('hmx-sim-picker [role=menu]')).toBeNull();
    });
  });
});
