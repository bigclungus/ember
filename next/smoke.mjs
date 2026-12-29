// Optional interactive smoke test. Start the staged server on loopback port
// 29420 and Chromium with --remote-debugging-port=29421, then run with Node 24.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { setTimeout as wait } from 'node:timers/promises';

const debug = '127.0.0.1:29421';
const url = 'http://127.0.0.1:29420/';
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

async function key(key, code, windowsVirtualKeyCode, text = '', modifiers = 0) {
  await send('Input.dispatchKeyEvent', {type: 'keyDown', key, code, windowsVirtualKeyCode, text, modifiers});
  await send('Input.dispatchKeyEvent', {type: 'keyUp', key, code, windowsVirtualKeyCode, modifiers});
}

async function inPage(fn) {
  const reply = await send('Runtime.evaluate', { expression: '(' + fn + ')()', awaitPromise:true, returnByValue:true });
  if (reply.exceptionDetails) throw Error(reply.exceptionDetails.exception?.description ?? 'Page error');
  return reply.result.value;
}

async function until(fn) {
  for (let i = 0; i < 100; i++) {
    if (await inPage(fn)) return;
    await wait(150);
  }
  throw Error('Timed out waiting for ' + fn);
}

// Only the model responses are synthetic. Exercise the real chat view, GPUI
// document, browser persistence and simulator, with no account or credentials.
function connectAgent() {
  const frame = document.querySelector('iframe').contentWindow;
  const field = window.field = id => frame.document.getElementById(id);
  window.requests = [];
  const get = frame.fetch.bind(frame);
  frame.fetch = async (url, opts) => {
    if (!String(url).startsWith('http://127.0.0.1:29422/')) return get(url, opts);
    if (!opts.body) return frame.Response.json({data:[{id:'sol-6.2'}]});
    const index = window.requests.push(JSON.parse(opts.body)) - 1;
    const call = [
      ['read', {path:'/main.mbr',line:'1'}],
      ['propose', {path:'/main.mbr',before:'Click a line number',after:'Select a line number'}],
      ['check', {language:'run',source:''}],
      ['propose', {path:'/src/created.mbr',before:'',after:'// hello'}],
    ][index];
    const message = {role:'assistant', content:call ? 'Interim '+index : 'Finished'};
    if (call) message.tool_calls=[{type:'function',id:'call_'+index,
      function:{name:call[0],arguments:JSON.stringify(call[1])}}];
    return frame.Response.json({choices:[{message, finish_reason:call?'tool_calls':'stop'}]});
  };
  field('manual').click();
  field('relay-url').value='http://127.0.0.1:29422/v1';
  field('connect-chat').click();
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

// Use actual touch events on the canvas. A swipe must scroll without invoking
// the button under the finger, including when the debugger expands the bar.
async function mobileToolbar() {
  await send('Emulation.setDeviceMetricsOverride', {width:390, height:844, deviceScaleFactor:1, mobile:true});
  await send('Emulation.setTouchEmulationEnabled', {enabled:true});
  await send('Page.navigate', {url});
  await result('check');
  await wait(1200);
  async function touch(from, to = from, y = 23) {
    const dispatch = (type, x) => send('Input.dispatchTouchEvent', {
      type, touchPoints:x == null ? [] : [{x, y}],
    });
    await dispatch('touchStart', from);
    if (from !== to) {
      for (let i = 1; i <= 10; i++) {
        await dispatch('touchMove', from + (to - from) * i / 10);
        await wait(35);
      }
      // Settle before lifting. GPUI treats a tap during a fling as a request to stop it.
      await wait(100);
    }
    await dispatch('touchEnd');
    await wait(600);
  }
  // Close the palette at its right edge. A clipped popup would intercept
  // the next touch on the activity bar toggle.
  await key('F1', 'F1', 112);
  await wait(500);
  await touch(355);
  await wait(300);
  const activityBar = () => inPage(() => localStorage.getItem('ember.ide.next.activityBar'));
  await touch(22);
  assert.equal(await activityBar(), 'hidden');
  await send('Page.reload');
  const original = (await result('check')).source;
  await wait(1200);
  // Native keyboard gestures are sent to the mirror, not the canvas.
  const source = () => inPage(() => JSON.parse(localStorage.getItem('ember.ide.next.v1')).files['main.mbr']);
  await key('a','KeyA',65,'',2);
  // Start the replacement with the same prefix as the selected sample.
  await until(() => document.querySelector('body > textarea')?.selectionEnd > 0);
  await send('Input.insertText', {text:'// mobile undo'});
  await until(() => JSON.parse(localStorage.getItem('ember.ide.next.v1')).files['main.mbr'] === '// mobile undo');
  await touch(144);
  assert.equal(await source(), original);
  await touch(188);
  assert.equal(await source(), '// mobile undo');
  assert.equal(await inPage(() => document.querySelector('body > textarea').dispatchEvent(
    new InputEvent('beforeinput',{inputType:'historyUndo',bubbles:true,cancelable:true}),
  )),false);
  await wait(500);
  assert.equal(await source(), original);
  await inPage(() => document.querySelector('body > textarea').dispatchEvent(
    new InputEvent('input',{inputType:'historyRedo',bubbles:true}),
  ));
  await wait(500);
  assert.equal(await source(), '// mobile undo');
  await touch(144);
  assert.equal(await source(), original);
  console.log('Mobile Undo, Redo and browser history input events restored the edited source');
  // Discard any debounced check from the edit before the playback tests.
  await send('Page.reload');
  await result('check');
  await wait(1200);
  // The editor undo stack was cleared by reload. The revision browser
  // still has the edit, and applying it creates a fresh undoable action.
  await touch(368,368,64);
  assert.equal(await source(), original);
  await touch(334,334,819);
  assert.equal(await source(), '// mobile undo');
  await touch(144);
  assert.equal(await source(), original);
  console.log('History survived reload, preview left the file intact and restore was undoable');
  await send('Page.reload');
  await result('check');
  await wait(1200);
  await touch(75);
  assert.match((await result('run')).output, /Program halted/);
  await touch(322);
  const paused = await result('debug');
  assert.ok(paused.paused);
  await touch(360, 30);
  // The toggle stays put while the buttons beside it scroll. Restoring the
  // bar here also checks that the hidden preference survived the reload.
  await touch(22);
  assert.equal(await activityBar(), 'visible');
  await touch(240); // Step one instruction, originally offscreen.
  const step = await result('step');
  assert.ok(step.paused && step.instructions > paused.instructions);
  await touch(49, 375);
  await touch(145);
  assert.match((await result('continue')).output, /Program halted/);
  console.log('Mobile toolbar swiped both ways and stepped the CPU');
  // Expand at the bottom, switch tabs across the top, then restore. While
  // expanded, the Output tab occupies the activity toggle's old position.
  await touch(324,324,675);
  await touch(22);
  assert.equal(await activityBar(), 'visible');
  await touch(90);
  await touch(198);
  await touch(145);
  await touch(324);
  await touch(22);
  assert.equal(await activityBar(), 'hidden');
  await touch(324,324,675);
  await touch(22);
  assert.equal(await activityBar(), 'hidden');
  await key('Escape', 'Escape', 27);
  await wait(500);
  await touch(22);
  assert.equal(await activityBar(), 'visible');
  console.log('Expanded mobile panels, switched tabs and returned by button and Escape');
  await mobileBoard(touch);
  await send('Page.navigate', {url:'about:blank'});
  await send('Emulation.setTouchEmulationEnabled', {enabled:false});
}

async function mobileBoard(touch) {
  // A private bank starts a real board worker without authorizing a TS device.
  // Use a separate fork so the desktop smoke tests keep their original files.
  await inPage(() => {
    const id = crypto.randomUUID().replaceAll('-', '');
    const files = {
      'main.s': 'mov a, 1\nhalt',
      'board.toml': `version = 1
base = 0xE0000
hz = 50000
parts = []
[[banks]]
name = "scratch"
system = false
bytes = 256
latency = 1
lanes = 1
interval = 1
policy = "round-robin"`,
    };
    localStorage.setItem('ember.ide.next.v1.fork.' + id, JSON.stringify({
      files, dirs:[], active:'main.s', entry:'main.s', tabs:['main.s'],
    }));
    localStorage.setItem('ember.ide.next.activityBar','hidden');
    history.replaceState(null, '', '#local=' + id);
  });
  await send('Page.reload');
  await result('check');
  await wait(1200);
  await touch(322); // Debug holds the board at its first instruction.
  await until(() => window.replies.some(r => r.ok && r.paused) && document.querySelector('#board-run')?.offsetHeight);
  await inPage(() => { window.testBoard = document.querySelector('#board-run'); });
  const bounds = () => inPage(() => {
    const {left, top, right, bottom} = window.testBoard.getBoundingClientRect();
    return {left, top, right, bottom};
  });
  const small = await bounds();
  assert.ok(small.left >= 0 && small.right <= 390 && small.right - small.left >= 370 &&
    small.top > 675 && small.bottom <= 819 && small.bottom - small.top >= 90, JSON.stringify(small));
  await touch(63,63,743); // Open the live bank inspector.
  await until(() => window.testBoard.querySelector('details')?.open);
  await touch(85,85,675); // Output
  await until(() => window.testBoard.isConnected && !window.testBoard.offsetHeight);
  await touch(26,26,675); // Board
  await until(() => window.testBoard === document.querySelector('#board-run') && window.testBoard.offsetHeight);
  assert.equal(await inPage(() => window.testBoard.querySelector('details')?.open), true);
  await touch(324,324,675); // Expand
  const full = await bounds();
  assert.ok(full.top > 23 && full.top < 65 && full.bottom >= 805 && full.bottom <= 844, JSON.stringify(full));
  await touch(324);
  assert.deepEqual(await bounds(), small);
  await key('F1','F1',112);
  await until(() => !window.testBoard.offsetHeight);
  await key('Escape','Escape',27);
  await until(() => window.testBoard.offsetHeight);
  await touch(366,366,675); // Closing the panel keeps the board alive.
  await until(() => window.testBoard.isConnected && !window.testBoard.offsetHeight);
  await key('j','KeyJ',74,'',2);
  await until(() => window.testBoard.offsetHeight);
  await key('F5','F5',116,'',8);
  await until(() => !window.testBoard.isConnected && !document.querySelector('#board-run'));
  await inPage(() => localStorage.setItem('ember.ide.next.activityBar','visible'));
  console.log('Mobile Board docked, hid, resumed and expanded without restarting its session');
}

let browserContextId;
try {
  ({browserContextId} = await send('Target.createBrowserContext', {disposeOnDetach: true}));
  const {targetId} = await send('Target.createTarget', {browserContextId, url: 'about:blank'});
  ({sessionId} = await send('Target.attachToTarget', {targetId, flatten: true}));
  await send('Page.enable');
  await send('Page.bringToFront');
  await send('Page.addScriptToEvaluateOnNewDocument', {source: `(${observe})();`});
  await mobileToolbar();
  await send('Emulation.setDeviceMetricsOverride', {width: 1300, height: 800, deviceScaleFactor: 1, mobile: false});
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
  const step = await result('over');
  assert.ok(step.paused && step.instructions > paused.instructions);

  // Editing while paused must leave the original CPU and controls alone.
  await click(412, 131);
  await key('x', 'KeyX', 88, 'x');
  await wait(1900);
  assert.equal(await inPage(() => window.replies.length), 0);
  await key('F10', 'F10', 121);
  const again = await result('over');
  assert.ok(again.paused && again.instructions > step.instructions);
  await key('F5', 'F5', 116, '', 8);
  const edited = await result('check');
  assert.notEqual(edited.source, initial.source);
  console.log('Typing left the paused CPU intact, and Stop checked the new source');
  await send('Page.reload', {ignoreCache: true});
  assert.equal((await result('check')).source, edited.source);
  console.log('Edited source survived reload');
  await wait(800);
  await key('i','KeyI',73,'',2);
  await until(() => !!document.querySelector('iframe')?.contentWindow.document.querySelector('#messages .welcome'));
  await inPage(connectAgent);
  await until(() => window.field('connect-status').textContent.includes('1 models'));
  assert.equal(await inPage(() => {
    const mode = window.field('chat-mode');
    mode.value='Agent';
    mode.onchange();
    window.field('question').value='Change my comment, run, then create a file.';
    window.field('send').click();
    return window.field('scope').value;
  }), 'workspace');
  await until(() => window.field('messages').innerText.includes('Finished'));
  const report = await inPage(() => ({
    initial: window.requests[0].messages.at(-1).content, messages:window.field('messages').innerText,
    files:JSON.parse(localStorage.getItem('ember.ide.next.v1')).files,
  }));
  assert.match(report.initial, /openTabs/);
  assert.doesNotMatch(report.initial,/triangular/);
  assert.match(report.messages, /Program halted/);
  assert.match(report.files['main.mbr'], /Select a line number/);
  assert.equal(report.files['src/created.mbr'], '// hello');
  await inPage(() => window.field('close-chat').click());
  await wait(600);
  await click(357,61);
  await wait(500);
  await click(425,132);
  await key('z','KeyZ',90,'',2);
  await until(() => JSON.parse(localStorage.getItem('ember.ide.next.v1')).files['main.mbr'].includes('Click a line number'));
  const files = await inPage(() => JSON.parse(localStorage.getItem('ember.ide.next.v1')).files);
  assert.equal(files['main.mbr'], edited.source);
  assert.equal(files['src/created.mbr'],'// hello');
  console.log('Agent edited, ran, created a file and allowed per-file undo');

  // These must be platform keyboard events. Paste bypasses surround and
  // completion key handlers in exactly the same way as in the desktop app.
  const current = () => inPage(() => JSON.parse(localStorage.getItem('ember.ide.next.v1')).files['main.mbr']);
  await key('a','KeyA',65,'',2);
  await key('[','BracketLeft',219,'[');
  await wait(450);
  assert.equal(await current(), '[' + edited.source + ']');
  await key('z','KeyZ',90,'',2);
  await wait(450);
  assert.equal(await current(), edited.source);
  await key('a','KeyA',65,'',2);
  await key('/','Slash',191,'',2);
  await wait(450);
  assert.match(await current(), /\/\/ fn triangular/);
  await key('/','Slash',191,'',2);
  await wait(450);
  assert.equal(await current(), edited.source);
  console.log('Wrap selection, Undo and toggle line comments');

  await key('a','KeyA',65,'',2);
  const prefix = 'mod linked_list { struct LinkedList<T> { size: Uint } }\nfn inspect(item: linked_list::';
  await send('Input.insertText', {text:prefix});
  await wait(500);
  await key('L','KeyL',76,'L',8);
  await key('i','KeyI',73,'i');
  await wait(650);
  await key('Enter','Enter',13);
  await wait(450);
  assert.equal(await current(), prefix + 'LinkedList');
  console.log('Completion kept the linked_list:: qualifier');
} finally {
  sessionId = undefined;
  try {
    if (browserContextId) await send('Target.disposeBrowserContext', {browserContextId});
  } finally {
    socket.close();
  }
}
