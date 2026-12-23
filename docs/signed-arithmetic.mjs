import {assemble} from '../build/web/assembler.js';
import {instantiateCpu} from '../build/web/cpu.js';
import fs from 'node:fs';
import assert from 'node:assert/strict';
const cpu=await instantiateCpu(fs.readFileSync(new URL('../dist/ember_cpu_web.wasm', import.meta.url)));
// Standalone probe, not compiler output. D and E are scratch here.
// Input words 128 and 129. Results at 130..133.
const p=assemble(`
; Signed less than. Toggle the high bits before comparing.
mov a, [128]
mov b, [129]
mov c, 1
shl c, 31
xor a, c
xor b, c
cmp a, b
mov c, 1
jlt less
mov c, 0
less: mov [130], c

; Sign-extending right shift. Keep x's sign mask in D.
mov a, [128]
mov b, [129]
mov c, a
shr c, 31
mov d, 0
sub d, c
xor a, d
shr a, b
xor a, d
mov [131], a

; Absolute values, unsigned division, sign restoration, then x - quotient*y.
mov a, [128]
mov b, [129]
mov c, b
shr c, 31
mov e, 0
sub e, c
xor a, d
sub a, d
xor b, e
sub b, e
xor e, d
div a, b
xor a, e
sub a, e
mov [132], a
mov b, [129]
mul a, b
mov b, [128]
sub b, a
mov [133], b
halt
#128
@asm:data 0,0`,cpu.encode);
const inputs=[-2147483648,-2147483647,-99,-7,-3,-1,0,1,2,3,7,30,31,32,33,127,2147483646,2147483647];
for(const x of inputs)for(const y of inputs){
  cpu.reset();
  p.words[128]=x>>>0; p.words[129]=y>>>0;
  for(const word of p.words) assert(cpu.append(word));
  let status=1;
  for(let n=0; n<100&&status===1;n++) status=cpu.step();
  assert.equal(cpu.memory_read(130),Number(x<y));
  assert.equal(cpu.memory_read(131),(y>>>0)>=32 ? x>>31 : x>>y);
  if (!y) { assert.equal(status, 10); continue; }
  assert.equal(status,12);
  assert.equal(cpu.memory_read(132),Math.trunc(x/y)|0);
  assert.equal(cpu.memory_read(133),(x%y)|0);
}
console.log('signed checks passed',inputs.length**2,'pairs');