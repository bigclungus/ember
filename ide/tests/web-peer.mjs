// Guest side of the opt-in native sharing smoke test. Bundle the current
// browser adapter so stale build artifacts can't hide wire changes.
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const invite = process.env.EMBER_TEST_INVITE ?? '';
if (!/^https:\/\/apps\.clung\.us\/ember\/#share=[a-f0-9]{64}$/.test(invite))
  throw Error('Expected an ephemeral invite from the native test');

// Stand in for the page and GPUI only. The session, Yjs, framing, encryption
// and network are the same ones the browser runs, with WebRTC unavailable.
let pageHide;
const fields = new Map();
function element() {
  return {
    children: [], setAttribute() {}, addEventListener() {},
    set innerHTML(html) {
      for (const [,id] of html.matchAll(/id="([^"]+)"/g)) fields.set('#'+id, element());
    },
    querySelector(selector) { return fields.get(selector); },
    append(...items) { this.children.push(...items); },
    replaceChildren() { this.children = []; },
    showModal() { this.open = true; }, close() { this.open = false; },
  };
}
globalThis.document = { body: element(), createElement: element, addEventListener() {}, hidden: false };
globalThis.location = new URL(invite);
globalThis.window = { setTimeout, setInterval, addEventListener(type, callback) {
  if (type === 'pagehide') pageHide = callback;
} };

const root = fileURLToPath(new URL('../../', import.meta.url));
const { buildSync } = createRequire(resolve(root, 'package.json'))('esbuild');
const { outputFiles } = buildSync({
  absWorkingDir: root, entryPoints: ['next/share.ts'], bundle: true,
  target: 'es2022', format: 'esm', write: false,
  // The real adapter derives its invitation base from the browser module URL.
  define: { 'import.meta.url': JSON.stringify(new URL('next/app.js',location).href) },
});
const { createShare } = await import('data:text/javascript;base64,' +
  Buffer.from(outputFiles[0].contents).toString('base64'));

const path = 'rtl/top.sv';
// Drop a real guest mailbox while keeping the native host online. The first
// rejoin sees a missing room, as it would during a relay restart.
let registration, disconnected = false, missed = false, rejoined = false;
const request = globalThis.fetch;
globalThis.fetch = async (url, init) => {
  const body = JSON.parse(init.body);
  if (body.op === 'join') {
    registration = {url, init, body};
    if (disconnected && !missed) {
      missed = true;
      return Response.json({}, {status:404});
    }
    if (missed && (body.ack !== 0 || body.revision !== -1)) throw Error('Stale mailbox cursor');
  }
  const response = await request(url, init);
  if (body.op === 'join' && response.ok && missed) rejoined = true;
  return response;
};
let project, failed = false, retrying = false;
const guest = createShare({
  status(label) { if (label === 'Ended') failed = true; retrying = label === 'Reconnecting…'; },
  error() { failed = true; },
});
const deadline = Date.now() + 35_000;
async function waitFor(predicate, message) {
  while (!predicate()) {
    const state = guest.poll();
    if (state) {
      if (state.entry !== 'main.mbr' || state.files['rom.hex'] !== 'ab' || Object.keys(state.files).length !== 3 || !Object.hasOwn(state.files,path))
        throw Error('Unexpected remote project');
      project = state;
      guest.select({path,start:0,end:0});
    }
    if (failed || Date.now() >= deadline) throw Error(message);
    await sleep(25);
  }
}
function append(text) {
  const next = project.files[path] + text;
  project = {...project,files:{...project.files,[path]:next}};
  if (!guest.save(project)) throw Error('Guest attempted to write local workspace');
  guest.select({path,start:next.length,end:next.length});
}

let result = 1;
try {
  guest.join();
  fields.get('#peer-name').value = 'WebTest';
  fields.get('#room-start').onclick();
  await waitFor(() => project?.files[path] === 'hello from native', 'No initial native project');
  // The initial sync closes the dialog. Reopen it to inspect the live peers.
  guest.toggle(project);
  await waitFor(() => fields.get('#peer-list').children.some(row =>
    row.textContent === 'NativeTest · rtl/top.sv · Relay'
  ), 'Missing native presence on relay');
  fields.get('#room-close').onclick();
  append(' & web');
  await waitFor(() => project.files[path] === 'hello from native & web!', 'No reply to the browser edit');
  const {url,init,body} = registration;
  disconnected = true;
  await request(url, {...init,signal:AbortSignal.timeout(8000),body:JSON.stringify({...body,op:'leave'})});
  await waitFor(() => missed && retrying, 'Guest did not keep retrying');
  append('!');
  await waitFor(() => rejoined && !retrying, 'No automatic rejoin');
  // The web sender coalesces keystrokes for 32ms before transmitting a batch.
  await sleep(1800);
  console.log('Web client received native project, presence and return edit, then rejoined with an offline edit');
  result = 0;
} catch (error) {
  console.error('Web sharing test failed:', error.message);
} finally {
  pageHide?.({ persisted: false });
  await sleep(250);
  process.exit(result);
}
