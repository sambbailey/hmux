import { Injectable } from '@angular/core';
import { Channel, invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export interface AgentDto {
  id: string;
  name: string;
  status: string;
}
export interface WorkspaceDto {
  id: string;
  name: string;
  path: string;
  agents: AgentDto[];
}
export interface StateDto {
  workspaces: WorkspaceDto[];
}
export interface AgentStatusEvent {
  agentId: string;
  status: string;
}
export interface AgentIdEvent {
  agentId: string;
}
export interface AgentUpdatedEvent {
  agentId: string;
  name: string;
}

type Unlisten = () => void;

@Injectable({ providedIn: 'root' })
export class AgmenApi {
  appVersion(): Promise<string> {
    return invoke<string>('app_version');
  }
  getState(): Promise<StateDto> {
    return invoke<StateDto>('get_state');
  }
  createWorkspace(name: string, path: string): Promise<WorkspaceDto> {
    return invoke<WorkspaceDto>('create_workspace', { name, path });
  }
  createAgent(workspaceId: string, name?: string): Promise<AgentDto> {
    return invoke<AgentDto>('create_agent', { workspaceId, name });
  }
  async attachPane(
    agentId: string,
    cols: number,
    rows: number,
    onData: (bytes: Uint8Array) => void,
  ): Promise<number> {
    const channel = new Channel<ArrayBuffer | number[]>();
    channel.onmessage = (msg) => {
      onData(msg instanceof Uint8Array ? msg : new Uint8Array(msg));
    };
    // The attach generation: pass it back to detachPane.
    return invoke<number>('attach_pane', { agentId, cols, rows, onData: channel });
  }
  writePane(agentId: string, data: string): Promise<void> {
    return invoke('write_pane', { agentId, data });
  }
  resizePane(agentId: string, cols: number, rows: number): Promise<void> {
    return invoke('resize_pane', { agentId, cols, rows });
  }
  /** Detach attach `gen` only; a stale generation is ignored by the backend. */
  detachPane(agentId: string, gen: number): Promise<void> {
    return invoke('detach_pane', { agentId, gen });
  }
  setFocusedAgent(agentId: string | null): Promise<void> {
    return invoke('set_focused_agent', { agentId });
  }
  stopAgent(agentId: string): Promise<void> {
    return invoke('stop_agent', { agentId });
  }
  removeAgent(agentId: string): Promise<void> {
    return invoke('remove_agent', { agentId });
  }
  renameAgent(agentId: string, name: string): Promise<AgentDto> {
    return invoke<AgentDto>('rename_agent', { agentId, name });
  }
  restartAgent(agentId: string): Promise<void> {
    return invoke('restart_agent', { agentId });
  }
  onAgentRemoved(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on<AgentIdEvent>('agent-removed', cb);
  }
  onAgentUpdated(cb: (e: AgentUpdatedEvent) => void): Promise<Unlisten> {
    return this.on<AgentUpdatedEvent>('agent-updated', cb);
  }
  onAgentStatus(cb: (e: AgentStatusEvent) => void): Promise<Unlisten> {
    return this.on<AgentStatusEvent>('agent-status', cb);
  }
  onFocusAgent(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on<AgentIdEvent>('focus-agent', cb);
  }
  onPaneExited(cb: (e: AgentIdEvent) => void): Promise<Unlisten> {
    return this.on<AgentIdEvent>('pane-exited', cb);
  }
  private on<T>(event: string, cb: (e: T) => void): Promise<Unlisten> {
    return listen<T>(event, (e) => cb(e.payload));
  }
}
