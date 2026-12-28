import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AboutYouDto, HmuxApi } from './api.service';
import { AboutYouService } from './about-you.service';

const dto = (over: Partial<AboutYouDto> = {}): AboutYouDto => ({
  available: true, writable: true, enabled: true, max: 30, rules: [], suggestions: [], ...over,
});

function setup(aboutYou = vi.fn().mockResolvedValue(dto())) {
  let onChange: (e: AboutYouDto) => void = () => {};
  const api = {
    aboutYou,
    onAboutYouChanged: vi.fn((cb: (e: AboutYouDto) => void) => ((onChange = cb), Promise.resolve(() => {}))),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  return { api, svc: TestBed.inject(AboutYouService), push: (e: AboutYouDto) => onChange(e) };
}

const flush = async () => {
  for (let i = 0; i < 3; i++) await Promise.resolve();
};

describe('AboutYouService', () => {
  it('fetches_once_then_follows_the_event', async () => {
    const t = setup(vi.fn().mockResolvedValue(dto({ rules: ['one'] })));
    t.svc.init();
    t.svc.forAgent('a1');
    await flush();
    expect(t.api.aboutYou).toHaveBeenCalledTimes(1);
    expect(t.svc.state()!.rules).toEqual(['one']);
    t.push(dto({ rules: ['two'] }));
    expect(t.svc.state()!.rules).toEqual(['two']);
  });

  it('an_event_during_the_fetch_wins', async () => {
    const t = setup(vi.fn().mockResolvedValue(dto({ rules: ['old'] })));
    t.svc.init();
    t.push(dto({ rules: ['new'] }));
    await flush();
    expect(t.svc.state()!.rules).toEqual(['new']);
  });

  it('for_agent_lists_only_that_tab_oldest_first', async () => {
    const t = setup();
    const mine = t.svc.forAgent('a1');
    await flush();
    t.push(dto({ suggestions: [
      { id: 9, agentId: 'a1', text: 'c' }, { id: 2, agentId: 'a2', text: 'b' }, { id: 3, agentId: 'a1', text: 'a' },
    ] }));
    expect(mine().map((s) => s.id)).toEqual([3, 9]);
  });

  it('a_partial_api_does_not_throw', () => {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] });
    const svc = TestBed.inject(AboutYouService);
    expect(() => svc.init()).not.toThrow();
    expect(svc.forAgent('a1')()).toEqual([]);
  });
});
