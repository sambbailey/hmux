import { Injectable, signal } from '@angular/core';

/** Ask the chat of `agentId` to show its item at block `mark`. */
@Injectable({ providedIn: 'root' })
export class ChatJump {
  readonly target = signal<{ agentId: string; mark: number } | null>(null);
}
