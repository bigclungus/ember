// Guest side of the opt-in native sharing smoke test. Run from the Rust test.
// Bundle the current web client so stale build artifacts can't hide wire changes.
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
const { buildSync } = createRequire(resolve(root, 'package.json'))('esbuild');
const { outputFiles } = buildSync({
  absWorkingDir: root, entryPoints: ['web/collab.ts'], bundle: true,
  target: 'es2022', format: 'esm', write: false,
});
const { collaboration } = await import('data:text/javascript;base64,' +
  Buffer.from(outputFiles[0].contents).toString('base64'));

const invite = process.env.EMBER_TEST_INVITE ?? '';
const secret = /^https:\/\/apps\.clung\.us\/ember\/#share=([a-f0-9]{64})$/.exec(invite)?.[1];
if (!secret) throw Error('Expected an ephemeral invite from the native test');

// Stand in for the DOM and Monaco only. Yjs, framing, encryption, network and
// the session state machine are the same ones the browser runs, with no WebRTC.
let pageHide;
function element() {
  return {
    classList: { toggle() {}, remove() {}, add() {} }, style: {}, children: [],
    append(...items) { this.children.push(...items); },
    replaceChildren() { this.children = []; },
    showModal() { this.open = true; }, close() { this.open = false; },
  };
}
const elements = new Map();
function getElementById(id) {
  if (!elements.has(id)) elements.set(id, element());
  return elements.get(id);
}
globalThis.document = { getElementById, createElement: element, addEventListener() {}, hidden: false };
globalThis.location = new URL('https://apps.clung.us/ember/');
globalThis.window = { setTimeout, setInterval, addEventListener(type, callback) {
  if (type === 'pagehide') pageHide = callback;
} };

const path = '/main.mbr';
let value, failed = false;
const guest = collaboration({
  editor: {
    createDecorationsCollection: () => ({ set() {} }), getModel: () => null,
    onDidChangeCursorSelection() {}, onDidChangeModel() {},
  },
  selected: () => path, allowed: p => p === path, lock() {},
  notify() { failed = true; },
  receive({ files, entry }) {
    if (entry !== path || files.size !== 1) failed = true;
    value = files.get(path);
  },
}, secret);
getElementById('peer-name').value = 'WebTest';

const deadline = Date.now() + 35_000;
async function waitFor(predicate, message) {
  while (!predicate()) {
    if (failed || Date.now() >= deadline) throw Error(message);
    await sleep(25);
  }
}
function append(text) {
  guest.edit(path, { changes: [{ rangeOffset: value.length, rangeLength: 0, text }] });
  value += text;
}

let result = 1;
try {
  await waitFor(() => value === 'hello from native', 'No initial native project');
  await waitFor(() => getElementById('peer-list').children.some(row =>
    row.children[0].textContent === 'NativeTest' && row.children[1].textContent === 'main.mbr · Relay'
  ), 'Missing native presence on relay');
  append(' & web');
  await waitFor(() => value === 'hello from native & web!', 'No reply to the browser edit');
  append('!');
  // The web sender coalesces keystrokes for 32ms before transmitting a batch.
  await sleep(600);
  console.log('Web client received native project, presence and return edit');
  result = 0;
} catch (error) {
  console.error('Web sharing test failed:', error.message);
} finally {
  pageHide?.({ persisted: false });
  await sleep(250);
  process.exit(result);
}
