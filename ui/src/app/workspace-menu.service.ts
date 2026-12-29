import { Injectable } from '@angular/core';
import { Menu, MenuItem, PredefinedMenuItem } from '@tauri-apps/api/menu';
import { ask } from '@tauri-apps/plugin-dialog';
import { AgentDto, WorkspaceDto } from './api.service';

export interface WorkspaceMenuHandlers {
  rename(): void;
  reveal(): void;
  remove(): void;
  /** A plain folder: turn it into a git repo so it gets the board and git panel. */
  enableBoard?(): void;
  /** A local repo: link it to the same project on a remote. */
  link?(): void;
  /** Add to the favorites, or take out. */
  favorite?(): void;
  /** Move one place in the saved order; null where it can go no further. Left out when it can't move at all. */
  move?: { up: (() => void) | null; down: (() => void) | null };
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
  /** Rename / Reveal / Enable board / Add to Favorites / Move Up / Move Down / Remove. Home (never renamed or removed) gets Reveal and Favorites only,
   *  and a remote's workspace has no Reveal (its folder is on another machine). */
  async open(ws: WorkspaceDto, handlers: WorkspaceMenuHandlers): Promise<void> {
    const local = !ws.connectionId;
    const reveal = () => MenuItem.new({ id: 'reveal', text: 'Reveal in Finder', action: () => handlers.reveal() });
    const enable = async () =>
      ws.isRepo === false && ws.trusted !== false && handlers.enableBoard
        ? [await MenuItem.new({ id: 'enable-board', text: 'Enable Board (git init)…', action: () => handlers.enableBoard?.() })]
        : [];
    const link =
      local && ws.isRepo !== false && handlers.link
        ? [await MenuItem.new({ id: 'link', text: 'Link to a remote…', action: () => handlers.link?.() })]
        : [];
    const favorite = handlers.favorite
      ? [
          await MenuItem.new({
            id: 'favorite',
            text: ws.favorite ? 'Remove from Favorites' : 'Add to Favorites',
            action: () => handlers.favorite?.(),
          }),
        ]
      : [];
    const step = (id: string, text: string, go: (() => void) | null) =>
      MenuItem.new({ id, text, enabled: !!go, action: () => go?.() });
    const move = handlers.move
      ? [
          await PredefinedMenuItem.new({ item: 'Separator' }),
          await step('move-up', 'Move Up', handlers.move.up),
          await step('move-down', 'Move Down', handlers.move.down),
        ]
      : [];
    const items = ws.isHome
      ? local
        ? [await reveal(), ...favorite]
        : favorite
      : [
          await MenuItem.new({ id: 'rename', text: 'Rename…', action: () => handlers.rename() }),
          ...(local ? [await reveal()] : []),
          ...(await enable()),
          ...link,
          ...favorite,
          ...move,
          await PredefinedMenuItem.new({ item: 'Separator' }),
          await MenuItem.new({ id: 'remove', text: 'Remove Workspace…', action: () => handlers.remove() }),
        ];
    if (!items.length) return;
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
      title: 'Remove Workspace',
      kind: 'warning',
      okLabel: 'Remove',
      cancelLabel: 'Cancel',
    });
  }

  /** Native dialog; true when the user agrees to `git init` this folder. hmux never does it on its own. */
  confirmGitInit(ws: WorkspaceDto): Promise<boolean> {
    return ask(
      `Run git init in ${ws.name}? The folder becomes a git repo with a first commit of its current files, ` +
        `so it gets the board and git panel. Nothing else changes.`,
      { title: 'Enable Board', kind: 'info', okLabel: 'Run git init', cancelLabel: 'Cancel' },
    );
  }
}
