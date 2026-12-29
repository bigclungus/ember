import { test } from 'node:test';
import assert from 'node:assert/strict';
import { BoardSession } from '../web/board-session.js';
import type { Board } from '../web/board.js';

test('headless board requires consent and streams GPUI controls, bindings and pixels', t => {
  const sent: unknown[] = [];
  let authorized = false, closed = false, started = 0;
  class Worker {
    constructor() { started++; worker = this; }
    onmessage!: (event: {data:unknown}) => void;
    postMessage(data:unknown) { sent.push(data); }
    terminate() { closed = true; }
  }
  let worker: Worker;
  for (const [name,value] of Object.entries({ Worker, confirm:() => authorized, window:globalThis })) {
    const before = Object.getOwnPropertyDescriptor(globalThis,name);
    Object.defineProperty(globalThis,name,{value,configurable:true});
    t.after(() => {
      if (before) Object.defineProperty(globalThis,name,before);
      else Reflect.deleteProperty(globalThis,name);
    });
  }

  const node = {base:0xe0000,irq:1,source:'/screen.ts',ports:{},bytes:16};
  const board: Board = {version:1,hz:50000,base:node.base,parts:[],nodes:[node],
    banks:[{name:'scratch',base:null,system:false,bytes:132,latency:1,lanes:1,interval:1,policy:'priority'}]};
  const program = {words:[0],symbols:new Map(),memoryBytes:1048576,stackBytes:0,stackEnabled:false};
  const create = () => new BoardSession(new URL('https://example.org/board-worker.js'),
    board,program,undefined,()=>'device source',()=>{},error=>assert.fail(error));
  assert.throws(create,/cancelled/);
  assert.equal(started,0);
  authorized = true;
  const session = create();
  t.after(()=>session.close());
  session.resume([8],true);
  assert.deepEqual(sent,[]);
  const reply = (data:unknown) => worker.onmessage({data});
  reply({ready:true});
  assert.deepEqual(sent.shift(),{type:'init',board,program,build:undefined,
    sources:new Map([[node.source,'device source']])});
  assert.deepEqual(sent.shift(),{type:'run',stops:[8],mode:undefined,first:true});
  const device = {name:'Screen',canvas:{width:1,height:1},registers:{},controls:{keyboard:true}};
  reply({meta:[device],driver:'bindings'});
  const words = new Uint32Array(33);
  words[0] = 0xfe0100ff;
  words[32] = 0x6768696a;
  const frame = {devices:[{key:7}],descriptions:['input'],cycles:13,instructions:8,banks:[words]};
  reply({frame});
  assert.deepEqual(JSON.parse(session.frame()),{
    cycles:13,instructions:8,running:true,finished:false,driver:'bindings',banks:board.banks,
    devices:[{...device,base:node.base,irq:1,source:node.source,regs:{key:7},status:'input'}],
  });
  assert.deepEqual(sent.shift(),{type:'paint'});
  const first = JSON.parse(session.bank('[0,0]'));
  assert.equal(first.length,128);
  assert.deepEqual(first.slice(0,4),[255,0,1,254]);
  session.input(0,0);
  assert.deepEqual(sent.shift(),{type:'input',index:0,value:0});
  reply({frame:{...frame,reason:'Breakpoint'}});
  assert.equal(JSON.parse(session.frame()).running,false);
  assert.equal(session.frame(),'');
  assert.deepEqual(JSON.parse(session.bank('[0,128]')),[106,105,104,103]);
  assert.deepEqual(JSON.parse(session.bank('[0,132]')),[]);
  const pixels = new Uint8Array([1,2,3,255]);
  reply({pictures:[pixels.buffer]});
  assert.equal(JSON.parse(session.frame()).devices[0].canvas.width,1);
  assert.deepEqual(session.picture(0),pixels);
  assert.equal(session.picture(0).length,0);
  session.close();
  assert.ok(closed);
});
