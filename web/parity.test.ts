import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { request, Op } from './toolchain.js';
import { compile } from './compiler.js';

test('native emberc and WASM agree on the complete build and include diagnostics', () => {
  const root = mkdtempSync(join(tmpdir(),'ember-'));
  try {
    const file = join(root,'main.ember');
    const main = '@!include(/math)\nfn main(){ let a: &3 Char = "ABC"; let s: &Char = a[..]; display[0] = id(s)[0]; }';
    const math = 'io display: TextOut = textOut(2);\nfn id<T>(x:T):T {x}';
    writeFileSync(file,main);
    writeFileSync(join(root,'math'),math);
    const cli = () => spawnSync('cargo',['run','--locked','--quiet','-p','ember-compiler','--bin','emberc',
      '--','--emit','json','-o','-',file],{encoding:'utf8'});
    const native = cli();
    assert.equal(native.status,0,native.stderr);
    const wasm = request(Op.Compile,JSON.stringify([main,{'/math':math}]));
    assert.deepEqual(wasm, JSON.parse(native.stdout));

    const broken = math.replace('{x}', '{missing}');
    writeFileSync(join(root,'math'),broken);
    const bad = cli();
    assert.equal(bad.status,1);
    const {at,reason} = compile(main,new Map([['/math',broken]])).error!;
    assert.equal(at.file,'/math');
    assert.ok(bad.stderr.endsWith('math:'+at.line+':'+at.col+': '+reason+'\n'),bad.stderr);
  } finally {
    rmSync(root,{recursive:true,force:true});
  }
});
