import { Injectable } from '@angular/core';
import { Menu, MenuItem, PredefinedMenuItem } from '@tauri-apps/api/menu';
import { ask } from '@tauri-apps/plugin-dialog';
import { AgentDto, WorkspaceDto } from './api.service';

export interface WorkspaceMenuHandlers {
  rename(): void;
  reveal(): void;
  remove(): void;
}

/** Confirm copy for removing a workspace. */
export function removeMessage(ws: Pick<WorkspaceDto, 'name'>, agents: AgentDto[]): string {
  const n = agents.length;
  const k = agents.filter((a) => a.status === 'running' || a.status === 'needs_you').length;
  return (
    `Remove ${ws.name} from hmux? Its ${n} agent(s) will be stopped. ` +
    `Files on disk are not touched.` +
    (k > 0 ? ` ${k} are still working.` : '')
  );
}

/** Native context menu and confirm dialog for rail tiles. */
@Injectable({ providedIn: 'root' })
export class WorkspaceMenuService {
  /** Rename / Reveal / Remove; Home (never renamed or removed) gets Reveal only. */
  async open(ws: WorkspaceDto, handlers: WorkspaceMenuHandlers): Promise<void> {
    const reveal = () => MenuItem.new({ id: 'reveal', text: 'Reveal in Finder', action: () => handlers.reveal() });
    const items = ws.isHome
      ? [await reveal()]
      : [
          await MenuItem.new({ id: 'rename', text: 'Rename…', action: () => handlers.rename() }),
          await reveal(),
          await PredefinedMenuItem.new({ item: 'Separator' }),
          await MenuItem.new({ id: 'remove', text: 'Remove Project…', action: () => handlers.remove() }),
        ];
    // Menu resources live Rust-side; close after the popup (as AgentMenuService).
    const resources: { close(): Promise<void> }[] = [...items];
    try {
      const menu = await Menu.new({ items });
      resources.push(menu);
      await menu.popup();
    } finally {
      await Promise.all(resources.map((r) => r.close().catch(() => {})));
    }
  }

  /** Native warning dialog; true when the user confirms removal. */
  confirmRemove(ws: WorkspaceDto, agents: AgentDto[] = ws.agents): Promise<boolean> {
    return ask(removeMessage(ws, agents), {
      title: 'Remove Project',
      kind: 'warning',
      okLabel: 'Remove',
      cancelLabel: 'Cancel',
    });
  }
}
