import { TestBed } from '@angular/core/testing';
import { HmuxApi, ModelPickDto, TicketDto } from '../api.service';
import { setClaudeModels } from '../model';
import { ModelPickComponent } from './model-pick.component';

const pick = (over: Partial<ModelPickDto> = {}): ModelPickDto => ({
  tier: 'stronger', by: 'planner', reason: 'Changes merging.', base: 'claude-sonnet-5-5', stronger: 'claude-opus-5-5', ...over,
});
const ticket = (modelPick?: ModelPickDto | null): TicketDto => ({ id: 7, modelPick }) as TicketDto;

describe('ModelPickComponent', () => {
  const api = { ticketPickModel: vi.fn(async (): Promise<void> => {}) };

  beforeEach(() => {
    api.ticketPickModel.mockReset().mockResolvedValue(undefined);
    setClaudeModels([{ value: 'claude-sonnet-5-5', name: 'Sonnet 5.5' }, { value: 'claude-opus-5-5', name: 'Opus 5.5' }]);
  });
  afterEach(() => {
    setClaudeModels([]);
    document.body.replaceChildren();
  });

  function setup(t: TicketDto) {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    const f = TestBed.createComponent(ModelPickComponent);
    f.componentRef.setInput('workspaceId', 'w1');
    f.componentRef.setInput('ticket', t);
    document.body.appendChild(f.nativeElement);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const trigger = () => el.querySelector<HTMLButtonElement>('.trigger')!;
    const open = () => {
      trigger().click();
      f.detectChanges();
      return [...el.querySelectorAll<HTMLElement>('[role=option]')];
    };
    const choose = async (label: string) => {
      open().find((o) => o.textContent?.trim() === label)!.click();
      await f.whenStable();
      await new Promise((r) => setTimeout(r));
      f.detectChanges();
    };
    const why = () => el.querySelector('.why')?.textContent?.trim();
    return { f, el, trigger, open, choose, why };
  }

  it('offers the Advisor\u2019s two models', () => {
    const { trigger, open } = setup(ticket(pick()));
    expect(trigger().textContent?.trim()).toBe('Opus 5.5');
    expect(trigger().getAttribute('aria-label')).toBe('Model this ticket starts on');
    expect(open().map((o) => o.textContent?.trim())).toEqual(['Sonnet 5.5', 'Opus 5.5']);
  });

  it('says why, by who picked', () => {
    const { f, why } = setup(ticket(pick()));
    expect(why()).toBe('Changes merging.');
    f.componentRef.setInput('ticket', ticket(pick({ by: 'owner', reason: '' })));
    f.detectChanges();
    expect(why()).toBe('Picked by you. A new plan keeps it.');
    f.componentRef.setInput('ticket', ticket(pick({ by: null, reason: '', tier: 'base' })));
    f.detectChanges();
    expect(why()).toBe('No pick in this plan, so it starts on the base model.');
  });

  it('saves the other choice, and nothing for the current one', async () => {
    const { choose, trigger } = setup(ticket(pick()));
    await choose('Opus 5.5');
    expect(api.ticketPickModel).not.toHaveBeenCalled();
    await choose('Sonnet 5.5');
    expect(api.ticketPickModel).toHaveBeenCalledExactlyOnceWith('w1', 7, 'base');
    expect(trigger().textContent?.trim()).toBe('Sonnet 5.5');
  });

  it('shows a refusal in the line and goes back to the saved value', async () => {
    api.ticketPickModel.mockRejectedValue('T-7 has already started');
    const { choose, trigger, why } = setup(ticket(pick()));
    await choose('Sonnet 5.5');
    expect(why()).toBe('T-7 has already started');
    expect(trigger().textContent?.trim()).toBe('Opus 5.5');
  });

  it('is nothing without a choice to make', () => {
    for (const modelPick of [null, undefined]) {
      TestBed.resetTestingModule();
      expect(setup(ticket(modelPick)).el.textContent?.trim()).toBe('');
    }
  });
});
