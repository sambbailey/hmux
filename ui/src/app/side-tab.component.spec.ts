import { ticketLookups } from './board/ticket-tab-icon.testing';
import { TestBed } from '@angular/core/testing';
import { type AgentDto, HmuxApi } from './api.service';
import { SideTabComponent, type TabHost } from './side-tab.component';
import { STATES, fakeServers, server } from './servers/testing';
import { tabHost } from './side-tab.testing';
import { TermLinks } from './term-link/term-link-store';
import { TERMINAL_ICON } from './terminal-icon';

const agent = (over: Partial<AgentDto> = {}): AgentDto => ({ id: 'a', name: 'Fix login', status: 'running', kind: 'acp', ...over });

describe('SideTabComponent', () => {
  beforeEach(() => TestBed.configureTestingModule({ providers: ticketLookups() }));

  function render(inputs: Record<string, unknown>, over: Partial<TabHost> = {}) {
    const f = TestBed.createComponent(SideTabComponent);
    document.body.appendChild(f.nativeElement);
    for (const [k, v] of Object.entries({ name: 'Fix login', host: { ...tabHost, ...over }, ...inputs })) f.componentRef.setInput(k, v);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    return { f, el, time: () => el.querySelector('.elapsed')?.textContent!.trim() ?? null };
  }
  afterEach(() => document.body.querySelectorAll('[ng-version]').forEach((e) => e.remove()));
  const burners: TabHost['burners'] = () => [{ id: 's', name: 's', state: 'active' }];

  it('a ticket at its checks says which and for how long, in place of its timer', () => {
    const at = render({ agent: agent({ status: 'done' }) }, { checks: () => 'queued 2:10', elapsed: () => '9:00' });
    expect(at.time()).toBe('queued 2:10');
    expect(render({ agent: agent({ status: 'done' }) }).time()).toBeNull();
  });

  it('shows a lead’s working subagents open and collapsed', () => {
    for (const rail of [false, true]) {
      const { el } = render({ agent: agent(), rail }, { burners });
      expect(el.querySelectorAll('hmx-burner-row .hmx-heat').length).toBe(1);
      expect(el.classList).toContain('with-burners');
    }
  });

  it('a shell on a saved server says ssh, and its dot is the connection’s', () => {
    const { svc, provider } = fakeServers();
    TestBed.configureTestingModule({ providers: [provider] });
    const shell = agent({ kind: 'shell', status: 'idle', name: 'web-1', server: { id: 'web-1' } });
    const { f, el } = render({ name: 'web-1', agent: shell });
    const dot = () => el.querySelector('hmx-agent-icon .dot')!.getAttribute('data-dot');
    expect(el.querySelector('.ssh.mono')!.textContent).toBe('ssh');
    expect(el.querySelector('hmx-agent-icon path')!.getAttribute('d')).toBe(TERMINAL_ICON);
    const dots = STATES.map((state) => {
      svc.servers.set([server({ state })]);
      f.detectChanges();
      return dot();
    });
    expect(dots).toEqual(['done', 'connecting', 'ask', 'stopped', 'stopped', 'idle']);
    expect(render({ agent: agent({ kind: 'shell' }) }).el.querySelector('.ssh')).toBeNull();
  });

  it('collapsed, an agent wears its reviewer’s dot; expanded, the reviewer has its own row', () => {
    const review: TabHost['review'] = () => 'working';
    const dot = (inputs: Record<string, unknown>) => render({ agent: agent(), ...inputs }, { review }).el.querySelector('.review')?.getAttribute('data-mark') ?? null;
    expect(dot({ rail: true })).toBe('working');
    expect(dot({ rail: false })).toBeNull();
    expect(dot({ rail: true, under: true })).toBeNull();
  });

  it('a ticket agent’s number stands apart from its title, also once it is renamed', () => {
    const parts = (name: string) => {
      const { el } = render({ name, agent: agent({ name, ticketOf: 'T-4.1' }) });
      return [el.querySelector('.tid')?.textContent, el.querySelector('.name')!.textContent];
    };
    expect(parts('T-4.1 Fix it')).toEqual(['T-4.1', 'Fix it']);
    expect(parts('Mine')).toEqual(['T-4.1', 'Mine']);
    expect(render({ name: 'T-4 talk', agent: agent() }).el.querySelector('.tid')).toBeNull();
  });

  it('a teammate wears its character, a reviewer a dot; neither has subagents of its own', () => {
    // An older remote sends no `teammate`: under a lead and not a review, it is one.
    const mate = render({ agent: agent({ name: 'api', status: 'needs_you' }), under: true }, { burners }).el;
    expect(mate.querySelector('hmx-mate-icon')!.getAttribute('data-job')).toBe('backend');
    expect(mate.querySelector('hmx-mate-icon .dot')!.getAttribute('data-dot')).toBe('needs_you');
    expect(mate.querySelector('.mate-dot, hmx-agent-icon, hmx-burner-row')).toBeNull();
    expect(render({ agent: agent({ name: 'api', job: 'docs' }), under: true }).el.querySelector('hmx-mate-icon')!.getAttribute('data-job')).toBe('docs');
    const review = render({ agent: agent({ reviewOf: 'x' }), under: true }, { burners }).el;
    expect(review.querySelector('.mate-dot')).toBeTruthy();
    expect(review.querySelector('hmx-mate-icon, hmx-agent-icon, hmx-burner-row')).toBeNull();
    expect(review.classList).toContain('reviewer');
    expect(mate.classList).not.toContain('reviewer');
  });

  it('a terminal team’s member gets a character from its name', () => {
    const { el } = render({ mate: { paneId: '%1', name: 'qa', status: 'running', done: false } });
    expect(el.querySelector('hmx-mate-icon')!.getAttribute('data-job')).toBe('tests');
    expect(el.querySelector('hmx-mate-icon .dot')!.getAttribute('data-dot')).toBe('running');
    expect(el.querySelector('.mate-dot')).toBeNull();
  });

  it('a teammate that needs you wears the ! on the rail too', () => {
    const { el } = render({ agent: agent({ status: 'needs_you' }), under: true, rail: true });
    expect(el.querySelector('.pill')!.textContent).toBe('!');
  });

  it('its time: until a limit lifts, else how long it is quiet, else how long it works', () => {
    const all = { limitResets: () => '16:10', quiet: () => '9m', elapsed: () => '3:05' };
    expect(render({ agent: agent() }, all).time()).toBe('16:10');
    expect(render({ agent: agent() }, { ...all, limitResets: () => null }).time()).toBe('quiet 9m');
    expect(render({ agent: agent() }, { elapsed: () => '3:05' }).time()).toBe('3:05');
    expect(render({ agent: agent(), under: true }, all).time()).toBeNull();
    expect(render({ agent: agent({ reviewOf: 'x' }), under: true }, all).time()).toBe('3:05');
    expect(render({ agent: agent({ kind: 'shell' }) }, all).time()).toBeNull();
  });

  it('who needs you wears the !, not a time', () => {
    const { el, time } = render({ agent: agent({ status: 'needs_you' }) }, { elapsed: () => '3:05' });
    expect(el.querySelector('.pill')!.textContent).toBe('!');
    expect(time()).toBeNull();
  });

  it('× and ⟳ do not open it', () => {
    const { f, el } = render({ agent: agent({ kind: 'shell', runName: 'dev', status: 'stopped' }) });
    const did: string[] = [];
    f.componentInstance.remove.subscribe(() => did.push('remove'));
    f.componentInstance.restart.subscribe(() => did.push('restart'));
    el.addEventListener('click', () => did.push('open'));
    el.querySelector<HTMLElement>('[aria-label="Run again: Fix login"]')!.click();
    el.querySelector<HTMLElement>('[aria-label="Remove Fix login"]')!.click();
    expect(did).toEqual(['restart', 'remove']);
  });

  it('a reviewer has no ×', () => {
    expect(render({ agent: agent({ reviewOf: 'x' }), under: true }).el.querySelector('.close')).toBeNull();
  });

  it('is renamed in place', () => {
    const renamed: (string | null)[] = [];
    const { el } = render({ agent: agent() }, { renaming: () => true, rename: (_, v) => renamed.push(v) });
    const box = el.querySelector('input')!;
    expect([box.value, document.activeElement]).toEqual(['Fix login', box]);
    box.value = 'Look';
    box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(renamed).toEqual(['Look', null]);
  });

  it('a sub-task’s ticket tab keeps its T-<epic>.<n> number, also on close', () => {
    const { el } = render({ ticket: 7, name: 'T-1.2 Mine' });
    expect(el.querySelector('[aria-label="Close T-1.2"]')).toBeTruthy();
    expect(el.textContent).toContain('T-1.2');
  });

  it('a ticket shows its number apart from its title', () => {
    const { el } = render({ ticket: 5, name: 'T-5 Mine' });
    expect([el.querySelector('.tid')!.textContent, el.querySelector('.name')!.textContent]).toEqual(['T-5', 'Mine']);
    expect(el.querySelector('[aria-label="Close T-5"]')).toBeTruthy();
  });

  it('a simulator that is shut down says so', () => {
    const { el, time } = render({ sim: { id: 's', udid: 'u', name: 'iPhone', kind: 'simulator' }, name: 'iPhone' }, { simState: () => 'off' });
    expect(time()).toBe('off');
    expect(el.classList).toContain('off');
  });

  it('a terminal its agent is using wears the agent’s mark, open and collapsed, and says so', async () => {
    TestBed.overrideProvider(HmuxApi, { useValue: { terminalUses: async () => [{ termId: 't', by: 'agent', agentId: 'a', name: 'Fix login', secret: false }] } });
    await TestBed.inject(TermLinks).refresh();
    const shell = agent({ id: 't', name: 'Sporerack', kind: 'shell', status: 'idle' });
    for (const rail of [false, true]) {
      const { el } = render({ agent: shell, name: 'Sporerack', rail });
      expect(el.querySelector('.by hmx-claude-mark')).toBeTruthy();
      expect(el.querySelector('.sr')!.textContent).toContain('Fix login is using it');
    }
    expect(render({ agent: agent({ id: 'u', kind: 'shell' }) }).el.querySelector('.by')).toBeNull();
  });
});
