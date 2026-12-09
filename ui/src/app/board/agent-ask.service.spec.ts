import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, OpenAskDto } from '../api.service';
import { AgentAskService } from './agent-ask.service';

const ask = (question: string): OpenAskDto => ({ workspaceId: 'w1', id: 1, question, detail: null, file: null, approval: false });

describe('AgentAskService', () => {
  it('drops an older reply that lands after a newer one', async () => {
    const replies: ((a: OpenAskDto | null) => void)[] = [];
    let onBoard!: () => void;
    const api = {
      ticketOpenAsk: vi.fn(() => new Promise<OpenAskDto | null>((r) => replies.push(r))),
      onBoardChanged: vi.fn((cb: () => void) => ((onBoard = cb), Promise.resolve(() => {}))),
    };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const svc = TestBed.inject(AgentAskService);
    const s = svc.forAgent('a1');
    onBoard();
    replies[1](ask('new'));
    await Promise.resolve();
    replies[0](ask('old'));
    await Promise.resolve();
    expect(s()?.question).toBe('new');
  });

  it('a fetch in flight when the owner answers does not bring the card back', async () => {
    const replies: ((a: OpenAskDto | null) => void)[] = [];
    const api = {
      ticketOpenAsk: vi.fn(() => new Promise<OpenAskDto | null>((r) => replies.push(r))),
      onBoardChanged: vi.fn(() => Promise.resolve(() => {})),
    };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const svc = TestBed.inject(AgentAskService);
    const s = svc.forAgent('a1');
    svc.clear('a1');
    replies[0](ask('stale'));
    await Promise.resolve();
    expect(s()).toBeNull();
  });
});
