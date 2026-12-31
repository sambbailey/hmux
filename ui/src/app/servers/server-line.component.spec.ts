import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import type { AgentDto, ServerState } from '../api.service';
import { ServerLineComponent } from './server-line.component';
import { fakeServers, server } from './testing';

const [connected, connecting, signIn]: ServerState[] = [{ kind: 'connected' }, { kind: 'connecting' }, { kind: 'signIn' }];
const offline: ServerState = { kind: 'offline', message: 'timed out' };
const changed: ServerState = { kind: 'hostKeyChanged', message: 'changed' };

/** `exit` absent: the shell runs. */
function line(state: ServerState, exit?: number) {
  TestBed.resetTestingModule();
  TestBed.configureTestingModule({ providers: [fakeServers([server({ state })]).provider] });
  const f = TestBed.createComponent(ServerLineComponent);
  const agent: AgentDto = { id: 'a', name: 'web-1 2', kind: 'shell', status: exit === undefined ? 'idle' : 'stopped', server: { id: 'web-1', exit } };
  f.componentRef.setInput('agent', agent);
  const again = vi.fn();
  f.componentInstance.again.subscribe(again);
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  return {
    again,
    text: [...el.querySelectorAll('span, button')].map((e) => e.textContent!.trim()).filter(Boolean).join(' '),
    spins: !!el.querySelector('.hmx-spin'),
    tone: el.querySelector('.hmx-set-dot')?.getAttribute('data-tone') ?? null,
    button: el.querySelector('button'),
  };
}

describe('ServerLineComponent', () => {
  it('a running shell says which machine it is on', () => {
    expect(line(connected)).toMatchObject({ text: 'web-1 deploy@web-1.example.com', tone: 'ok', button: null });
    expect(line(connecting).text).toBe('web-1 deploy@web-1.example.com Connecting…');
    expect(line(offline)).toMatchObject({ text: 'web-1 deploy@web-1.example.com Offline', tone: 'err' });
  });

  it('a sign-in says what it is good for', () => {
    expect(line(signIn)).toMatchObject({ text: 'Sign in once. Other shells on web-1 reuse it. hmux does not save it.', tone: 'warn', button: null });
  });

  it('a lost connection reconnects by itself', () => {
    for (const s of [connecting, offline]) expect(line(s, 255)).toMatchObject({ text: 'web-1 Connection lost. Reconnecting…', spins: true, button: null });
  });

  it('once back, it offers a new shell', () => {
    expect(line(connected, 255).text).toBe('web-1 is back. This shell ended. New shell');
  });

  it('any other end is only that', () => {
    for (const [s, exit] of [[connected, 0], [connecting, 0], [connected, 130], [signIn, 255], [changed, 255]] as const) {
      expect(line(s, exit)).toMatchObject({ text: 'web-1 This shell ended. New shell', spins: false, tone: null });
    }
  });

  it('New shell asks once', () => {
    const l = line(connected, 0);
    l.button!.click();
    expect(l.again).toHaveBeenCalledTimes(1);
  });
});
