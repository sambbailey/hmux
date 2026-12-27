import { TestBed } from '@angular/core/testing';
import { HmuxApi, TriggersDto } from '../api.service';
import { SchedulesService } from './schedules.service';
import { scheduleApi, trigger, triggers } from './schedules.testing';

const flush = () => new Promise((r) => setTimeout(r));
const LAST = { ticketId: 9, label: 'T-9', ms: 0, reason: null };

function setup(data = triggers([trigger(1)])) {
  const api = scheduleApi(data);
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  return { api, svc: TestBed.inject(SchedulesService) };
}

describe('SchedulesService', () => {
  it('loads the workspace and refetches when its board changes', async () => {
    const { api, svc } = setup();
    await svc.open('w1');
    expect(svc.data()?.triggers.length).toBe(1);
    api.fire('other');
    expect(api.triggerList).toHaveBeenCalledTimes(1);
    api.fire('w1');
    expect(api.triggerList).toHaveBeenCalledTimes(2);
  });

  it('a failed list leaves no data and reports nothing', async () => {
    const { api, svc } = setup();
    api.triggerList.mockRejectedValue('unknown method');
    const errors: string[] = [];
    await svc.open('w1', (m) => errors.push(m));
    expect(svc.data()).toBeNull();
    expect(errors).toEqual([]);
  });

  it('a failed refetch keeps the last list, a failed first load for a workspace does not', async () => {
    const { api, svc } = setup();
    await svc.open('w1');
    api.triggerList.mockRejectedValue('connection lost');
    await svc.refetch();
    expect(svc.data()?.triggers.length).toBe(1);
    await svc.open('w2');
    expect(svc.data()).toBeNull();
  });

  it.each(['your_review', 'merge_failed'] as const)('is stuck on %s', async (result) => {
    const { svc } = setup(triggers([trigger(1, { last: { ...LAST, result } })]));
    await svc.open('w1');
    expect(svc.stuck()).toBe(true);
  });

  it('ignores a late reply for a workspace that is no longer open', async () => {
    const { api, svc } = setup();
    let late!: (d: TriggersDto) => void;
    api.triggerList.mockImplementationOnce(() => new Promise<TriggersDto>((r) => (late = r)));
    const first = svc.open('w1');
    await svc.open('w2');
    late(triggers([]));
    await first;
    expect(svc.data()?.triggers.length).toBe(1);
  });

  it('forgets everything when closed', async () => {
    const { api, svc } = setup();
    await svc.open('w1');
    svc.close();
    await flush();
    api.fire('w1');
    expect(svc.data()).toBeNull();
    expect(api.triggerList).toHaveBeenCalledTimes(1);
  });

  it('is stuck only when a last ticket needs you', async () => {
    const { svc, api } = setup(triggers([trigger(1, { last: { ...LAST, result: 'review' } })]));
    await svc.open('w1');
    expect(svc.stuck()).toBe(false);
    api.triggerList.mockResolvedValue(triggers([trigger(1, { last: { ...LAST, result: 'needs_you' } })]));
    await svc.refetch();
    expect(svc.stuck()).toBe(true);
  });

  it('toggle changes only enabled, then refetches', async () => {
    const t = trigger(1);
    const { api, svc } = setup(triggers([t]));
    await svc.open('w1');
    await svc.toggle(t);
    expect(api.triggerUpdate).toHaveBeenCalledWith('w1', 1, {
      name: t.name, schedule: t.schedule, description: 'Do it', acceptance: 'Done', enabled: false,
    });
    expect(api.triggerList).toHaveBeenCalledTimes(2);
  });

  it('a refused toggle is reported', async () => {
    const { api, svc } = setup();
    api.triggerUpdate.mockRejectedValue('no such schedule');
    const errors: string[] = [];
    await svc.open('w1', (m) => errors.push(m));
    await svc.toggle(trigger(1));
    expect(errors).toEqual(['no such schedule']);
  });
});
