#!/usr/bin/env node
// The smallest ACP adapter: it answers each prompt with the prompt's own text,
// so chat tabs work under Proof with no model behind them.
import { createInterface } from 'node:readline';

const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
let sessions = 0;

createInterface({ input: process.stdin }).on('line', (line) => {
  let m;
  try {
    m = JSON.parse(line);
  } catch {
    return;
  }
  if (m.id === undefined || !m.method) return;
  const result = (value) => send({ id: m.id, result: value });
  switch (m.method) {
    case 'initialize':
      return result({ protocolVersion: 1, agentCapabilities: { loadSession: false }, authMethods: [] });
    case 'session/new':
    case 'session/load':
      return result({ sessionId: `echo-${++sessions}`, configOptions: [] });
    case 'session/prompt': {
      const text = (m.params.prompt ?? []).map((block) => block.text ?? '').join('');
      send({
        method: 'session/update',
        params: {
          sessionId: m.params.sessionId,
          update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } },
        },
      });
      return result({ stopReason: 'end_turn' });
    }
    default:
      return result({});
  }
});
