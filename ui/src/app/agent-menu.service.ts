import { Injectable } from '@angular/core';
import { Menu, MenuItem, PredefinedMenuItem } from '@tauri-apps/api/menu';
import { ask } from '@tauri-apps/plugin-dialog';
import { AgentDto } from './api.service';

export type AgentMenuAction = 'rename' | 'restart' | 'stop' | 'remove';

export interface AgentMenuEntry {
  action: AgentMenuAction;
  text: string;
  enabled: boolean;
}

/** Menu layout for an agent row; `null` is a separator. */
export function agentMenuEntries(agent: AgentDto): (AgentMenuEntry | null)[] {
  return [
    { action: 'rename', text: 'Rename…', enabled: true },
    { action: 'restart', text: 'Restart', enabled: true },
    { action: 'stop', text: 'Stop', enabled: agent.status !== 'stopped' },
    null,
    { action: 'remove', text: 'Remove Agent', enabled: true },
  ];
}

/** Native context menu and confirm dialog for agent rows. */
@Injectable({ providedIn: 'root' })
export class AgentMenuService {
  /** Pop up the native menu for `agent` at the cursor; `onAction` gets the choice. */
  async show(agent: AgentDto, onAction: (a: AgentMenuAction) => void): Promise<void> {
    const items = await Promise.all(
      agentMenuEntries(agent).map((e) =>
        e === null
          ? PredefinedMenuItem.new({ item: 'Separator' })
          : MenuItem.new({
              id: e.action,
              text: e.text,
              enabled: e.enabled,
              action: () => onAction(e.action),
            }),
      ),
    );
    const menu = await Menu.new({ items });
    await menu.popup();
  }

  /** Native warning dialog; true when the user confirms removal. */
  confirmRemove(agent: AgentDto): Promise<boolean> {
    return ask(`Remove ${agent.name}? Its Claude session will be stopped.`, {
      title: 'Remove Agent',
      kind: 'warning',
      okLabel: 'Remove',
      cancelLabel: 'Cancel',
    });
  }
}
