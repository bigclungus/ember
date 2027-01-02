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

async function inPage(fn, arg) {
  const reply = await send('Runtime.evaluate', { expression: '(' + fn + ')(' + JSON.stringify(arg) + ')', awaitPromise:true, returnByValue:true });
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
  const frame = window;
  window.requests = [];
  const get = frame.fetch.bind(frame);
  frame.fetch = async (url, opts) => {
    if (!String(url).startsWith('http://127.0.0.1:29422/')) return get(url, opts);
    if (!opts.body) return frame.Response.json({data:[{id:'sol-6.2'}]});
    if (!String(url).endsWith('/v1/responses')) throw Error("Wrong relay endpoint");
    const request = JSON.parse(opts.body);
    // Reject the continuation immediately after a write, as a hosted
    // relay would when a provider can't replay encrypted reasoning.
    if (window.requests.length === 2 && !window.rejected) {
      window.rejected = request;
      return new Response(null, {status:400});
    }
    const index = window.requests.push(request) - 1;
    if (index === 3) await new Promise(resolve => { window.allowCreation = resolve; });
    const call = [
      ['read', {path:'/main.mbr',line:'1'}],
      ['propose', {path:'/main.mbr',before:'Click a line number',after:'Select a line number'}],
      ['check', {language:'run',source:''}],
      ['propose', {path:'/src/created.mbr',before:'',after:'// hello'}],
      null, // Agent finishes.
      null, // Stopped stream.
      ['search', {query:'hello'}],
      ['read', {path:'src/created.mbr',line:'1'}],
    ][index];
    const text = call ? 'Interim '+index : 'Finished';
    const output = [{type:'message', role:'assistant', status:'completed', id:'msg_'+index,
      content:[{type:'output_text',text,annotations:[]}]}];
    if (call) output.unshift({type:'reasoning', id:'rs_'+index, encrypted_content:'opaque', content:[]});
    if (call) output.push({type:'function_call', id:'fc_'+index, call_id:'call_'+index,
      status:'completed', name:call[0],arguments:JSON.stringify(call[1])});
    const response = {id:'resp_'+index,status:'completed',output};
    if (index === 5) {
      opts.signal.addEventListener('abort', () => { window.stopped = true; }, {once:true});
      return new Response(new ReadableStream({start(controller) {
        controller.enqueue(new TextEncoder().encode('data: {"type":"response.output_text.delta","delta":"partial"}\n\n'));
      }}), {headers:{'content-type':'text/event-stream'}});
    }
    if (index % 2) return Response.json(response);
    const events = [
      {type:'response.output_text.delta',output_index:0,delta:text},
      ...output.map((item, output_index)=>({type:'response.output_item.done',output_index,item})),
      {type:'response.completed',response:{...response,output:[]}},
    ];
    return new Response(events.map(event=>'data: '+JSON.stringify(event)+'\n\n').join(''),
      {headers:{'content-type':'text/event-stream'}});
  };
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

// GPUI paints the window into a GPU canvas. Check the composited edges, not
// just the CSS behind it. Leave room for individual controls and scrollbars.
async function checkEdges(view) {
  const {data} = await send('Page.captureScreenshot', {format:'png', captureBeyondViewport:false});
  const colors = await inPage(async png => {
    const bytes = Uint8Array.from(atob(png), c => c.charCodeAt(0));
    const image = await createImageBitmap(new Blob([bytes], {type:'image/png'}));
    const {width, height} = image;
    const ctx = new OffscreenCanvas(width, height).getContext('2d');
    ctx.drawImage(image, 0, 0);
    image.close();
    const tint = document.querySelector('meta[name="theme-color"]').content;
    const rgb = tint.slice(1).match(/../g).map(hex => parseInt(hex, 16));
    function matches(y) {
      const row = ctx.getImageData(0, y, width, 1).data;
      let count = 0;
      for (let x = 0; x < width; ++x) {
        if (rgb.every((c, i) => Math.abs(row[4*x+i] - c) <= 1)) count++;
      }
      return count / width;
    }
    return {tint, top:[matches(0), matches(3)], bottom:[matches(height-1), matches(height-4)]};
  }, data);
  for (const edge of ['top','bottom']) {
    // At 390px the hover target and Run button span up to 29% of row 3.
    const [outer, inner] = colors[edge];
    assert.ok(outer > 0.85 && inner > 0.65, view + ' ' + edge + ' ' + JSON.stringify(colors));
  }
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
  await checkEdges('editor');
  await touch(21,21,110); // Chat takes the whole screen.
  await checkEdges('chat');
  await touch(338,338,17);
  await checkEdges('chat settings');
  await touch(368,368,17);
  await checkEdges('back to editor');
  // Close the palette at its right edge. A clipped popup would intercept
  // the next touch on the activity bar toggle.
  await key('F1', 'F1', 112);
  await wait(500);
  await checkEdges('palette');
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
  await touch(368,368,100); // Local history in the editor toolbar.
  await checkEdges('history');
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
  // The right toggle must work on the first tap, even when Debug already
  // requested the dock. Copy from the actual CPU view, not the worker.
  async function copyRegisters() {
    await inPage(() => { window.copied = ''; });
    await touch(372,372,64);
    const text = await inPage(() => window.copied);
    assert.match(text, /PC = 0x[0-9A-F]{8}/, 'Mobile CPU inspector must expose register values');
    return text;
  }
  await touch(368);
  await checkEdges('CPU inspector');
  const registers = await copyRegisters();
  await touch(272); // Step over with the inspector still open.
  const over = await result('over');
  assert.ok(over.paused && over.instructions > paused.instructions);
  assert.notEqual(await copyRegisters(), registers);
  await touch(368);
  console.log('Mobile CPU inspector opened, updated while stepping and closed');
  await touch(340, 8);
  // The toggle stays put while the buttons beside it scroll. Restoring the
  // bar here also checks that the hidden preference survived the reload.
  await touch(22);
  assert.equal(await activityBar(), 'visible');
  await touch(240); // Step one instruction, originally offscreen.
  const step = await result('step');
  assert.ok(step.paused && step.instructions > over.instructions);
  await touch(49, 375);
  await touch(145);
  assert.match((await result('continue')).output, /Program halted/);
  console.log('Mobile toolbar swiped both ways and stepped the CPU');
  // Expand at the bottom, switch tabs across the top, then restore. While
  // expanded, the Output tab occupies the activity toggle's old position.
  await touch(324,324,675);
  await checkEdges('expanded output');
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
  await mobileRtl(touch);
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
  // GPUI paints into a single canvas. Observe its pulls from the board
  // worker and verify the controls by touching their actual positions.
  await inPage(() => {
    const probe = window.boardProbe = {started:0, stopped:0, polls:0};
    const host = EmberNext.host;
    EmberNext.host = (op, data) => {
      const result = host(op, data);
      if (op === 'board-frame') probe.polls++;
      if (op === 'board-bank') {
        probe.offset = JSON.parse(data)[1];
        probe.bytes = JSON.parse(result).length;
      }
      return result;
    };
    window.Worker = class extends Worker {
      constructor(...args) {
        super(...args);
        if (args[1]?.name === 'Ember board') {
          probe.started++;
          this.terminate = () => { probe.stopped++; super.terminate(); };
        }
      }
    };
  });
  async function hidden() {
    const before = await inPage(() => window.boardProbe.polls);
    await wait(400);
    const state = await inPage(() => window.boardProbe);
    assert.equal(state.polls, before, 'Hidden devices must stop polling');
    assert.equal(state.stopped, 0, 'Switching panels must keep the board alive');
  }
  await touch(322); // Debug holds the board at its first instruction.
  await until(() => window.replies.some(r => r.ok && r.paused) && window.boardProbe.offset === 0);
  assert.equal(await inPage(() => window.boardProbe.bytes), 128);
  assert.equal(await inPage(() => document.querySelector('#board-run') === null), true);
  await touch(359,359,764); // Next page in the docked bank inspector.
  await until(() => window.boardProbe.offset === 128 && window.boardProbe.bytes === 128);
  await touch(85,85,675); // Output
  await hidden();
  await inPage(() => { delete window.boardProbe.offset; });
  await touch(26,26,675); // Board
  await until(() => window.boardProbe.offset === 128);
  await touch(324,324,675); // Expand
  await checkEdges('expanded board');
  await touch(225,225,111); // Previous page, now near the top.
  await until(() => window.boardProbe.offset === 0);
  await touch(324);
  await touch(359,359,764);
  await until(() => window.boardProbe.offset === 128);
  await touch(366,366,675); // Closing the panel keeps the board alive.
  await hidden();
  await inPage(() => { delete window.boardProbe.offset; });
  await key('j','KeyJ',74,'',2);
  await until(() => window.boardProbe.offset === 128);
  assert.equal(await inPage(() => window.boardProbe.started), 1);
  await key('F5','F5',116,'',8);
  await until(() => window.boardProbe.stopped === 1);
  // Attach an editable template through the shared Setup panel. Never run it.
  await key('F1','F1',112);
  await wait(500);
  await send('Input.insertText', {text:'Configure hardware'});
  await wait(300);
  await touch(90,90,111);
  await wait(600);
  await checkEdges('expanded setup');
  await touch(56,56,65); // Add device in expanded Setup
  await touch(65,65,354); // Counter
  await until(() => {
    const key = 'ember.ide.next.v1.fork.' + location.hash.slice('#local='.length);
    const {files} = JSON.parse(localStorage.getItem(key));
    return files['counter.ts'] && files['board.toml'].includes('/counter.ts') && files['board.toml'].includes('scratch');
  });
  await inPage(() => localStorage.setItem('ember.ide.next.activityBar','visible'));
  console.log('Mobile GPUI Board paged private RAM, hid, resumed, expanded and attached a Counter');
}

async function mobileRtl(touch) {
  const key = await inPage(() => {
    const id = crypto.randomUUID().replaceAll('-', '');
    const key = 'ember.ide.next.v1.fork.' + id;
    const files = {
      'main.mbr': 'fn main() {}',
      'top.sv': 'module top; endmodule',
      'boot.hex': '00',
    };
    localStorage.setItem(key, JSON.stringify({
      files, dirs:[], active:'main.mbr', entry:'main.mbr', tabs:['main.mbr'],
    }));
    history.replaceState(null, '', '#local=' + id);
    return key;
  });
  await send('Page.reload');
  await result('check');
  await wait(1200);
  const workspace = () => inPage(k => JSON.parse(localStorage.getItem(k)), key);
  await touch(155,155,100); // RTL should prefer source over the alphabetically first ROM.
  const rtl = await workspace();
  assert.equal(rtl.active, 'top.sv');
  assert.equal(rtl.entry, 'main.mbr');
  await touch(93,93,100); // Software
  assert.equal((await workspace()).active, 'main.mbr');
  await touch(21,21,72); // Files
  await checkEdges('mobile Explorer');
  await touch(140,140,208); // boot.hex under RTL
  assert.equal((await workspace()).active, 'boot.hex');
  // Selecting a file must dismiss Explorer and expose the selector again.
  await touch(93,93,100);
  assert.equal((await workspace()).active, 'main.mbr');
  console.log('Mobile switched between Software and RTL and opened a ROM from Files');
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
  await wait(700);
  assert.equal(await inPage(() => document.querySelector('iframe') === null), true);
  await inPage(connectAgent);
  await click(1248,65); // Chat settings
  await wait(450);
  await click(1014,192);
  await wait(200);
  await send('Input.insertText', {text:'http://127.0.0.1:29422/v1'});
  await wait(350);
  await click(1080,280); // Connect
  await wait(950);
  await click(1033,684); // Agent
  await wait(350);
  await click(993,635);
  await wait(250);
  await send('Input.insertText', {text:'Change my comment, run, then create a file.'});
  await wait(350);
  await click(1265,683);
  // A background file creation must leave focus in the chat composer.
  await until(() => !!window.allowCreation);
  await click(999,635);
  await wait(300);
  await send('Input.insertText',{text:'follow'});
  await inPage(() => { window.allowCreation(); });
  await until(() => window.requests.length >= 5 &&
    JSON.parse(localStorage.getItem('ember.ide.next.v1')).files['src/created.mbr']);
  await wait(800);
  await send('Input.insertText',{text:' up'});
  await wait(350);
  await click(1265,683);
  await until(() => window.requests.length === 6);
  assert.match(await inPage(() => JSON.stringify(window.requests[5].input.at(-1))), /follow up/);
  const report = await inPage(() => ({
    initial:JSON.stringify(window.requests[0].input),
    tools:window.requests[0].tools.map(t=>t.name),
    rejected:window.rejected.input,
    retried:window.requests[2].input,
    replay:window.requests[4].input.filter(i=>i.type==="function_call_output").map(i=>i.call_id),
    messages:JSON.stringify(window.requests[4].input),
    files:JSON.parse(localStorage.getItem('ember.ide.next.v1')).files,
  }));
  assert.deepEqual(report.tools.sort(), ['check','propose','read','reference','search']);
  assert.deepEqual(report.rejected.find(i => i.type === 'reasoning'),
    {type:'reasoning',id:'rs_0',encrypted_content:'opaque',summary:[]});
  assert.deepEqual(report.retried, report.rejected.filter(i => i.type !== 'reasoning')
    .map(({id, ...item}) => item));
  assert.match(JSON.stringify(report.retried), /Applied to the workspace/);
  assert.deepEqual(report.replay, ['call_0','call_1','call_2','call_3']);
  assert.match(report.initial, /open_tabs/);
  assert.doesNotMatch(report.initial,/triangular/);
  assert.match(report.messages, /Program halted/);
  assert.match(report.files['main.mbr'], /Select a line number/);
  assert.equal(report.files['src/created.mbr'], '// hello');
  await wait(550);
  await click(1265,683); // Stop while the browser is reading a partial SSE response.
  await until(() => window.stopped);
  await wait(350);
  await click(969,684); // Switch back to Ask after an Agent turn.
  await wait(300);
  await click(993,635);
  // Wait for GPUI to route the hidden textarea to the composer after Stop.
  await wait(250);
  await send('Input.insertText',{text:'Explain this.'});
  await until(() => document.querySelector('body > textarea')?.value === 'Explain this.');
  await wait(400);
  await click(1265,683);
  await until(() => window.requests.length === 9);
  const ask = await inPage(() => ({
    initial: JSON.stringify(window.requests[6].input),
    replay: window.requests[7].input.some(i => i.type === 'reasoning'),
    tools: window.requests.slice(6).map(r => r.tools.map(t => t.name).sort()),
    results: window.requests[8].input.filter(i => i.type === 'function_call_output').map(i => i.output),
    files: JSON.parse(localStorage.getItem('ember.ide.next.v1')).files,
  }));
  assert.match(ask.initial, /open_tabs/);
  assert.equal(ask.replay, true, 'a new question starts with full replay');
  assert.doesNotMatch(ask.initial, /triangular|\/\/ hello/);
  assert.deepEqual(ask.tools, Array(3).fill(['read','reference','search']));
  assert.equal(ask.results.length, 2);
  for (const result of ask.results) assert.match(result, /created.mbr:1 \/\/ hello/);
  assert.deepEqual(ask.files, report.files);
  console.log('Ask searched and read through Pi with read-only tools on every turn');
  await wait(500);
  await click(1279,64);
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
