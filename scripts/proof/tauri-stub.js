// Stands in for the Tauri app, so the built UI runs in a plain browser and
// talks to a real hmux-daemon. Only the app's own commands are answered here;
// everything else goes from the UI to the daemon over its websocket.
// `proof` is set by proof.mjs: { port, token, folder }.
(() => {
  const proof = window.__PROOF__;
  const calls = [];
  window.__PROOF_CALLS__ = calls;
  let next = 1;
  const answers = {
    server_connection: () => ({ port: proof.port, token: proof.token }),
    app_flavor: () => 'prod',
    app_version: () => '0.0.0-proof',
    app_install_id: () => ({ id: 'proof-install', name: 'proof' }),
    remotes_list: () => [],
    remote_status: () => ({}),
    voice_status: () => ({ supported: false }),
    'plugin:dialog|open': () => proof.folder,
    'plugin:event|listen': () => next++,
    'plugin:event|unlisten': () => null,
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main', windowLabel: 'main' } },
    transformCallback: () => next++,
    unregisterCallback: () => {},
    convertFileSrc: (p) => p,
    invoke: async (cmd) => {
      calls.push({ cmd, answered: cmd in answers });
      return cmd in answers ? answers[cmd]() : null;
    },
  };
})();
