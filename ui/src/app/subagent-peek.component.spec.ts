import { ComponentFixture, TestBed } from '@angular/core/testing';
import { AcpBlocksEvent, ChatBlock, HmuxApi } from './api.service';
import { SubagentPeekComponent } from './subagent-peek.component';

const text = (t: string): ChatBlock => ({ kind: 'text', text: t });

describe('SubagentPeekComponent', () => {
  let f: ComponentFixture<SubagentPeekComponent>;
  let el: HTMLElement;
  let push: (e: AcpBlocksEvent) => void;
  let store: Record<string, ChatBlock[]>;
  const unlisten = vi.fn();
  const api = {
    acpBlocks: vi.fn(async (id: string, from: number) => ({ blocks: store[id].slice(from), next: store[id].length })),
    onAcpBlocks: vi.fn((cb: (e: AcpBlocksEvent) => void) => ((push = cb), Promise.resolve(unlisten))),
    acpResume: vi.fn(),
    acpPrompt: vi.fn(),
    setFocusedAgent: vi.fn(),
  };
  const flush = async () => {
    for (let i = 0; i < 6; i++) {
      await Promise.resolve();
      f.detectChanges();
    }
  };
  async function open(id = 's1') {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    f = TestBed.createComponent(SubagentPeekComponent);
    el = f.nativeElement;
    f.componentRef.setInput('agentId', id);
    f.componentRef.setInput('name', 'tests');
    f.componentRef.setInput('running', true);
    await flush();
  }
  beforeEach(() => {
    vi.clearAllMocks();
    store = { s1: [text('one')], s2: [text('other')] };
  });

  it('renders the subagent blocks and follows new ones', async () => {
    await open();
    expect(el.querySelector('.who')!.textContent!.trim()).toBe('tests');
    expect(el.textContent).toContain('one');
    store['s1'].push(text('two'));
    push({ agentId: 's1', from: 1 });
    await flush();
    expect(el.textContent).toContain('one');
    expect(el.textContent).toContain('two');
    push({ agentId: 'someone', from: 0 });
    expect(api.acpBlocks).toHaveBeenCalledTimes(2);
  });

  it('keeps room for its scrollbar and never scrolls sideways, so its column stays put', async () => {
    await open();
    const s = getComputedStyle(el.querySelector('.scroll')!);
    expect(s.getPropertyValue('scrollbar-gutter')).toBe('stable');
    expect(s.overflowX).toBe('hidden');
  });

  it('says so when there is nothing yet', async () => {
    store['s1'] = [];
    await open();
    expect(el.textContent).toContain('Nothing to show yet.');
  });

  it('never resumes, prompts or focuses it', async () => {
    await open();
    expect(api.acpResume).not.toHaveBeenCalled();
    expect(api.acpPrompt).not.toHaveBeenCalled();
    expect(api.setFocusedAgent).not.toHaveBeenCalled();
  });

  it('ignores a late reply for the one shown before', async () => {
    let late!: (p: { blocks: ChatBlock[]; next: number }) => void;
    api.acpBlocks.mockImplementationOnce(() => new Promise((r) => (late = r)));
    await open('s1');
    f.componentRef.setInput('agentId', 's2');
    await flush();
    late({ blocks: [text('one')], next: 1 });
    await flush();
    expect(el.textContent).toContain('other');
    expect(el.textContent).not.toContain('one');
  });

  it('stops listening when it goes', async () => {
    await open();
    f.destroy();
    await Promise.resolve();
    expect(unlisten).toHaveBeenCalled();
  });
});
