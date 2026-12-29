import { test } from 'node:test';
import assert from 'node:assert/strict';
import { compile, sourceSpan } from './compiler.js';
import { cpuExports } from './cpu.js';
import { instance } from './toolchain.js';
import { loadImage, sourceFrames, staticBindings, visibleBindings } from './runtime.js';
import { describe } from './value.js';

function pause(source: string, line: number) {
  const build = compile(source);
  assert.ok(build.program, build.error?.message);
  const cpu = cpuExports(instance);
  loadImage(cpu, build.program, build);
  for (let i = 0; i < 2000; i++) {
    if (build.locations[cpu.pc()]?.line === line) return {cpu, build};
    assert.equal(cpu.step(), 1);
  }
  assert.fail('did not reach breakpoint');
}

test('recursive calls retain their own arguments, call sites and scoped names', () => {
  const {cpu, build} = pause(`fn descend(n: Uint): Uint {
    let x = n + 1
    let x = x + 10
    if n == 0 {
      return x
    }
    descend(n - 1)
  }
  fn main() {
    let result = descend(2)
  }`, 5);
  const frames = sourceFrames(cpu, build);
  assert.deepEqual(frames.map(f => f.fn.node.text), ['descend', 'descend', 'descend', 'main']);
  assert.deepEqual(frames.map(f => sourceSpan(build, build.locations[f.pc]).line), [5,7,7,10]);
  assert.deepEqual(frames.map(f => visibleBindings(f).map(v => [v.node.text, cpu.memory_read(f.fp! + v.offset)])),
    [[['n',0],['x',11]],[['n',1],['x',12]],[['n',2],['x',13]],[]]);
  assert.equal(sourceFrames(cpu,build,2).length,2);
  assert.equal(sourceFrames({...cpu, register_f:()=>frames[0].fp!+1},build).length,0);
  assert.equal(sourceFrames({...cpu, memory_read:()=>frames[0].fp!},build).length,1);
});

test('a pointer into a caller reads live storage while statics stay separate', () => {
  const state = pause(`struct Player { name: &Char, hp: Uint, scores: &3 Uint }
static lives: Uint = 3
fn update(player: *Player, damage: Uint): Uint {
    let remaining = player.hp - damage
    let alive = remaining > 0
    player.hp = remaining
    remaining
}
fn turn(p: *Player): Uint {
    let amount = 8
    update(p, amount)
}
fn main() {
    let hero = Player { name: "Alma", hp: 50, scores: [1, 2, 3] }
    let score = turn(&hero)
}`, 6);
  const {cpu, build} = state;
  const frames = sourceFrames(cpu, build);
  const vars = visibleBindings(frames[0]);
  assert.deepEqual(vars.map(v => v.node.text), ['player','damage','remaining','alive']);
  const ptr = vars[0];
  const hero = visibleBindings(frames[2])[0];
  const target = describe(state, ptr.type, frames[0].fp! + ptr.offset).target!;
  assert.equal(target, frames[2].fp! + hero.offset);
  const [name,hp] = describe(state,hero.type,target).shape!.fields;
  assert.equal(describe(state,name.type,target+name.offset).preview, '"Alma"');
  const readHp = () => describe(state,hp.type,target+hp.offset).text;
  assert.equal(readHp(),'50');
  for (let i=0;i<100 && readHp()==='50';i++) assert.equal(cpu.step(),1);
  assert.equal(readHp(),'42');
  const [lives] = staticBindings(build);
  assert.equal(lives.name,'lives');
  assert.equal(describe(state,lives.type,lives.address).text,'3');
});

test('assembly entry does not interpret the caller frame as its own locals', () => {
  const {cpu,build} = pause(`asm fn raw() {
    nop
    ret
  }
  fn main() { let x=4; raw(); }`,2);
  const frames=sourceFrames(cpu,build);
  assert.equal(frames.length,1);
  assert.equal(frames[0].raw,true);
  assert.deepEqual(visibleBindings(frames[0]),[]);
});

test('the debugger follows Ember frames on a relocated stack', () => {
  const {cpu, build} = pause(`asm fn launch() {
    mov sp, 4096
    mov f, 0
    call worker
    halt
  }
  fn worker() {
    let x = 42
    let y = x + 1
  }
  fn main() { launch() }`, 9);
  const [worker] = sourceFrames(cpu, build);
  assert.equal(worker.fn.node.text, 'worker');
  assert.ok(worker.fp! < 4096);
  const x = visibleBindings(worker).find(v => v.node.text === 'x')!;
  assert.equal(cpu.memory_read(worker.fp! + x.offset), 42);
});
