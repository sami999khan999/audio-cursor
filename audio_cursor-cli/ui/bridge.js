// The way to the Rust side: call() asks for something, onStatus() hears what is going on.
const waiting = new Map();
const listeners = new Set();
let last = 0;

window.bridge = {
  reply(id, ok, value) {
    const { resolve, reject } = waiting.get(id) ?? {};
    waiting.delete(id);
    ok ? resolve?.(value) : reject?.(new Error(value));
  },
  status(status) { for (const hear of listeners) hear(status); },
};

export function call(name, args = {}) {
  return new Promise((resolve, reject) => {
    const id = ++last;
    waiting.set(id, { resolve, reject });
    window.ipc.postMessage(JSON.stringify({ id, name, args }));
  });
}

// one of the background process's own requests
export const ask = (action, more = {}) => call('ask', { action, ...more });
export const onStatus = (hear) => listeners.add(hear);
