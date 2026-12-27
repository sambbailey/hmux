import { vi } from 'vitest';
import { BoardChangedEvent, TriggerDto, TriggersDto } from '../api.service';

export function trigger(id: number, over: Partial<TriggerDto> = {}): TriggerDto {
  return {
    id, name: `Schedule ${id}`, schedule: { every: 'days', days: [1], at: '06:00' }, description: 'Do it', acceptance: 'Done',
    enabled: true, nextRunMs: Date.now() + 3_600_000, skippedMs: null, last: null, ...over,
  };
}

export function triggers(list: TriggerDto[] = [], over: Partial<TriggersDto> = {}): TriggersDto {
  return { triggers: list, timeZone: null, unattended: false, autoStart: true, ...over };
}

/** A stand-in for the schedule calls; `fire` sends `board-changed` to every listener. */
export function scheduleApi(data: TriggersDto) {
  const listeners = new Set<(e: BoardChangedEvent) => void>();
  return {
    triggerList: vi.fn(async (_ws: string): Promise<TriggersDto> => data),
    triggerUpdate: vi.fn(async () => data.triggers[0]),
    onBoardChanged: vi.fn(async (cb: (e: BoardChangedEvent) => void) => {
      listeners.add(cb);
      return () => void listeners.delete(cb);
    }),
    fire: (workspaceId: string) => listeners.forEach((cb) => cb({ workspaceId })),
  };
}
