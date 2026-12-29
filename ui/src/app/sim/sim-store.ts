import { Injectable, computed, inject, signal } from '@angular/core';
import { Subject } from 'rxjs';
import { HmuxApi, SimDeviceDto, SimListDto, SimTabDto, WorkspaceDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';

/** This Mac's iOS simulators, and whether the workspace on screen shows them. */
@Injectable({ providedIn: 'root' })
export class SimStore {
  private readonly api = inject(HmuxApi);
  private readonly workspaces = inject(WorkspaceStore);
  private readonly list = signal<SimListDto>({ available: false, reason: null, devices: [] });
  /** Settings › Simulators › Show simulators. */
  readonly wanted = signal(true);
  /** A pane asks for Settings › Simulators. */
  readonly settings$ = new Subject<void>();
  /** A pane asks to show another simulator's tab. */
  readonly show$ = new Subject<string>();
  /** Events received, so a list asked for before one does not replace it. */
  private events = 0;

  private readonly here = computed(() => this.list().available && this.wanted());
  /** Simulators can be opened in this workspace: Xcode is there, they are switched on, and it is on this Mac. */
  readonly available = computed(() => this.here() && !this.workspaces.workspace()?.connectionId);
  /** Xcode's simulators are on this Mac, shown or not. */
  readonly installed = computed(() => this.list().available);
  /** Why there are none, in the runtime's words. */
  readonly reason = computed(() => this.list().reason);
  readonly devices = computed(() => this.list().devices);

  device(udid: string): SimDeviceDto | null {
    return this.devices().find((d) => d.udid === udid) ?? null;
  }

  /** The name of the agent using it. */
  agentOn(udid: string): string | null {
    const user = this.device(udid)?.user;
    return user?.by === 'agent' ? user.name : null;
  }

  /** The workspace's simulator tabs; none while simulators are not shown there. */
  tabs(ws: WorkspaceDto | null): SimTabDto[] {
    if (!ws || ws.connectionId || !this.here()) return [];
    return (ws.sims ?? []).map((s) => ({ ...s, kind: 'simulator' }));
  }

  /** Follow the runtime's list; returns how to stop. */
  start(): Promise<() => void> {
    return this.api.onSimulatorsChanged((l) => {
      this.events++;
      this.list.set(l);
    });
  }

  /** Ask for the list. A runtime that has no simulators (too old, or not a Mac) leaves it as it was. */
  async refresh(): Promise<void> {
    const seen = this.events;
    try {
      const l = await this.api.listSimulators();
      if (seen === this.events) this.list.set(l);
    } catch {
      /* no simulators there */
    }
  }
}
