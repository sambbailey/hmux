// hmux-acp: the Claude and Codex ACP adapters in one executable, so hmux ships
// one JavaScript runtime instead of two.
//
//   hmux-acp claude [adapter flags]
//   hmux-acp codex  [adapter flags]
//
// The name is taken out of argv before the adapter loads: both adapters read
// their own flags from it, and start serving while they are imported.
const [name] = process.argv.splice(2, 1);
if (name === "claude") {
  await import("./node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js");
} else if (name === "codex") {
  await import("./node_modules/@agentclientprotocol/codex-acp/dist/index.js");
} else {
  console.error("usage: hmux-acp claude|codex [flags]");
  process.exit(2);
}
