// Optional interactive smoke test. Start the staged server on loopback port
// 29420 and Chromium with --remote-debugging-port=29421, then run with Node 24.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { setTimeout as wait } from 'node:timers/promises';

const debug = '127.0.0.1:29421';
const url = 'http://127.0.0.1:29420/next/';
const version = await fetch(`http://${debug}/json/version`, { redirect: 'error' }).then(r => r.json());
const socket = new WebSocket(`ws://${debug}${new URL(version.webSocketDebuggerUrl).pathname}`);
await once(socket, 'open');
let id = 0;
let sessionId;
const pending = new Map();
socket.onmessage = ({ data }) => {
  const reply = JSON.parse(data);
  pending.get(reply.id)?.(reply);
};
async function send(method, params = {}, session = sessionId) {
  const number = ++id;
  const {promise, resolve, reject} = Promise.withResolvers();
  const timer = setTimeout(() => reject(Error(`Timeout in ${method}`)), 15000);
  pending.set(number, resolve);
  try {
    socket.send(JSON.stringify({id: number, method, params, sessionId: session}));
    const {error, result} = await promise;
    if (error) throw Error(`${method} failed: ${error.message}`);
    return result;
  } finally {
    clearTimeout(timer);
    pending.delete(number);
  }
}

async function click(x, y) {
  for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
    await send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
  }
}

async function key(key, code, windowsVirtualKeyCode, text = '') {
  await send('Input.dispatchKeyEvent', {type: 'keyDown', key, code, windowsVirtualKeyCode, text});
  await send('Input.dispatchKeyEvent', {type: 'keyUp', key, code, windowsVirtualKeyCode});
}

// Observe the real compiler responses. No test hooks or mock CPU in the app.
function observe() {
  window.replies = [];
  // Observe writes inside this context without touching the host clipboard.
  navigator.clipboard.writeText = async text => { window.copied = text; };
  window.Worker = class extends Worker {
    constructor(...args) {
      super(...args);
      this.addEventListener('message', ({data}) => {
        if (!data) return;
        const {ok, output, instructions, paused} = data;
        window.replies.push({ok, output, instructions, paused, action: this.action, source: this.source});
      });
    }
    postMessage(request, ...options) {
      this.action = request.action;
      this.source = request.files?.['main.mbr'];
      super.postMessage(request, ...options);
    }
  };
}

async function result(action) {
  const until = Date.now() + 30000;
  while (Date.now() < until) {
    await wait(150);
    const {result} = await send('Runtime.evaluate', {
      expression: 'document.querySelector("canvas")?.width && !document.querySelector("#loading") && window.replies?.shift()',
      returnByValue: true,
    });
    const reply = result?.value;
    if (!reply) continue;
    assert.equal(reply.action, action, reply.output);
    assert.ok(reply.ok, reply.output);
    console.log(action, reply.output.split('\n')[0]);
    // The GPUI event loop polls the worker queue before repainting.
    await wait(400);
    return reply;
  }
  throw Error('Timed out waiting for ' + action);
}

let browserContextId;
try {
  ({browserContextId} = await send('Target.createBrowserContext', {disposeOnDetach: true}));
  const {targetId} = await send('Target.createTarget', {browserContextId, url: 'about:blank'});
  ({sessionId} = await send('Target.attachToTarget', {targetId, flatten: true}));
  await send('Page.enable');
  await send('Page.bringToFront');
  await send('Emulation.setDeviceMetricsOverride', {width: 1300, height: 800, deviceScaleFactor: 1, mobile: false});
  await send('Page.addScriptToEvaluateOnNewDocument', {source: `(${observe})();`});
  await send('Page.navigate', {url});
  const initial = await result('check');
  assert.match(initial.output, /Compiled main\.mbr/);
  await wait(1200); // Allow the first frame of results to paint on software WebGL.
  // Drag over the output while the source editor has focus.
  for (const [type,x,buttons] of [['mousePressed',283,1],['mouseMoved',405,1],
    ['mouseMoved',552,1],['mouseReleased',552,0]]) {
    await send('Input.dispatchMouseEvent',{type,x,y:662,button:'left',buttons,clickCount:1});
    await wait(120);
  }
  for (const type of ['keyDown','keyUp']) {
    await send('Input.dispatchKeyEvent',{type,key:'c',code:'KeyC',modifiers:2,windowsVirtualKeyCode:67});
  }
  await wait(250);
  assert.equal((await send('Runtime.evaluate', {expression:'window.copied'})).result.value,initial.output);
  console.log('Output selection copied');
  await click(1250, 22);
  assert.match((await result('run')).output, /Program halted/);
  await click(1000, 22);
  assert.match((await result('test')).output, /1 passed .* 0 failed/);
  await click(1078, 22);
  const paused = await result('debug');
  assert.ok(paused.paused);
  await key('F10', 'F10', 121);
  const step = await result('step');
  assert.ok(step.paused && step.instructions > paused.instructions);

  // Edit the introductory comment through the GPUI canvas. Recompiling the
  // exact same edit on reload exercises both saving and restoring the file.
  await click(412, 131);
  await key('x', 'KeyX', 88, 'x');
  const edited = await result('check');
  assert.notEqual(edited.source, initial.source);
  await send('Page.reload', {ignoreCache: true});
  assert.equal((await result('check')).source, edited.source);
  console.log('Edited source survived reload');
} finally {
  sessionId = undefined;
  try {
    if (browserContextId) await send('Target.disposeBrowserContext', {browserContextId});
  } finally {
    socket.close();
  }
}
