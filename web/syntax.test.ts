import { test } from 'node:test';
import assert from 'node:assert/strict';
import { colorLine, assemblyRanges, colorMixed } from './syntax.js';
import { lex } from './language.js';
import { ops, registers } from './assembler.js';

function colors(line: string, mode: 'assembly' | 'source') {
  const tokens = colorLine(line,mode);
  assert.equal(tokens.map(t=>t.text).join(''),line);
  return tokens.filter(t=>t.color).map(t=>[t.text,t.color]);
}

test('source syntax keeps coloring after invalid input without changing compiler errors', () => {
  const line = '\tfn fact(n: Uint) -> Uint { ? return n * fact(0xA); } // <script>\n';
  assert.deepEqual(colors(line,'source'), [
    ['fn','keyword'],['fact','symbol'],['Uint','type'],['->','operator'],['Uint','type'],
    ['return','keyword'],['*','operator'],['fact','symbol'],['0xA','number'],['// <script>','comment'],
  ]);
  assert.throws(()=>lex(line), /Unexpected character/);
  assert.deepEqual(colors('io key: TextIn = textIn(_);','source'),[
    ['io','keyword'],['TextIn','type'],['=','operator'],['textIn','symbol'],['_','keyword'],
  ]);
});

test('labels, offsets, instructions and registers are case insensitive in assembly', () => {
  for (const name of Object.keys(ops)) {
    assert.equal(colors(name.toLowerCase(),'assembly')[0][1],'instruction');
  }
  for (const reg of registers) assert.equal(colors('push '+reg,'assembly')[1][1],'register');
  assert.deepEqual(colors('again: MoV A, [sp - 0b10] ; %skip','assembly'),[
    ['again:','symbol'],['MoV','instruction'],['A','register'],['[','operator'],['sp','register'],
    ['-','operator'],['0b10','number'],[']','operator'],['; %skip','comment'],
  ]);
  assert.deepEqual(colors('call add','assembly'),[['call','instruction'],['add','symbol']]);
});

test('literal semicolons and percent signs are not comments or macro references', () => {
  assert.deepEqual(colors('@pp:define count, 12','assembly'),[
    ['@pp:define','directive'],['count','constant'],['12','number'],
  ]);
  assert.deepEqual(colors('@asm:data "hi;%name", %count, \';\', "incomplete\n','assembly'),[
    ['@asm:data','directive'],['"hi;%name"','string'],['%count','constant'],["';'",'string'],['"incomplete','string'],
  ]);
  assert.deepEqual(colors('#1000','assembly'),[['#','directive'],['1000','number']]);
});

test('embedded asm switches highlighters even on a shared line',()=>{
  const text = "fn main(){ asm { mov a, '}' } let x = 1; }\nasm fn f(){\n ret ; }\n}";
  const ranges = assemblyRanges(text);
  const lines = text.split('\n');
  const runs=lines.map((line,i)=>colorMixed(line,'source',ranges.get(i)));
  assert.equal(runs.map(row=>row.map(r=>r.text).join('')).join('\n'),text);
  assert.ok(runs[0].some(t=>t.text==='mov'&&t.color==='instruction'));
  assert.ok(runs[0].some(t=>t.text==='let'&&t.color==='keyword'));
  assert.ok(runs[2].some(t=>t.text==='ret'&&t.color==='instruction'));
});

test('slice types and fields highlight in Ember source',()=>{
  const parts=colors('let s: &Char = a[..]; s.ptr[s.size - 1]', 'source');
  assert.ok(parts.some(([s,c])=>s==='&' && c==='operator'));
  assert.deepEqual(parts.filter(([s])=>s==='ptr'||s==='size'),[['ptr','symbol'],['size','symbol']]);
});

test('include directives respect Ember strings, comments and raw assembly',()=>{
  const directive = '@!include(/lib/math)';
  assert.deepEqual(colors(directive,'source'),[[directive,'directive']]);
  const text = '// '+directive+'\n"'+directive+'"\nasm fn f() {\n'+directive+'\n}\n'+directive;
  assert.equal(lex(text).filter(t=>t.kind==='include').length,1);
});

test('Ember generic declarations and calls color function names and parameters',()=>{
  assert.deepEqual(colors('sizeOf<Uint>()','source'),[
    ['sizeOf','symbol'],['<','operator'],['Uint','type'],['>','operator']
  ]);
  const parts = colors('fn id<T>(x: T): T { x } id<Uint>(1)','source');
  assert.deepEqual(parts.filter(([name])=>name==='id' || name==='T'),[
    ['id','symbol'],['T','type'],['T','type'],['T','type'],['id','symbol']
  ]);
});

test('both repo spellings are single directives with a revision',()=>{
  for(const prefix of ['!@','@!']){
    const line=prefix+'repo(std, https://github.com/example/repo.git, dev/api)';
    assert.deepEqual(colors(line,'source'),[[line,'directive']]);
    assert.equal(lex(line)[0].kind,'repo');
  }
});
