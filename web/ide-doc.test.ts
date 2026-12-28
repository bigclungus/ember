import { test } from 'node:test';
import assert from 'node:assert/strict';
import { compile } from './compiler.js';
import { lex } from './language.js';
import { projectSymbols, definition, documentation, symbols, keywordHelp, type Model } from './ide-language.js';

function model(id: string, text: string) {
  const lines = text.split('\n');
  return {
    id,
    getValue: () => text,
    getLineContent: (n: number) => lines[n - 1],
    getLanguageId: () => 'ember',
    getVersionId: () => 1,
    getWordAtPosition: ({ lineNumber, column }: { lineNumber: number; column: number }) => {
      const word = lines[lineNumber - 1].slice(column - 1).match(/^\w+/)?.[0];
      return word ? { word, startColumn: column } : null;
    },
  } as unknown as Model;
}

test('nested let bindings are indexed at their own names without skips or annotations', () => {
  const src = 'fn main(){ let (a,\n [b, _, c]): (Uint, &3 Byte) = pair(); }';
  assert.deepEqual(symbols(model('local',src)).filter(s=>s.kind==='let').map(s=>[s.name,s.line,s.col]),
    [['a',1,17],['b',2,3],['c',2,9]]);
});

test('full-line /// comments attach across ordinary comments, preserving Markdown and CRLF locations', () => {
  const group = '  /// One\r\n  ///\r\n  ///   two\r\n';
  const source = group + 'asm fn noop() { ret }\nfn main() { let s = "/// no" }';
  const build = compile(source);
  assert.equal(build.error, undefined);
  assert.equal(build.ast!.children[0].docs, 'One\n\n  two');
  assert.equal(build.tokens[0].start, group.length);
  assert.equal(
    build.assembly,
    compile(source.replaceAll('///', '//').replace('"// no"', '"/// no"')).assembly,
  );
  for (const gap of ['\n', '//// divider\n']) {
    assert.equal(lex(group + gap + 'fn main(){}')[0].docs, undefined);
  }
  assert.equal(
    lex('fn f(){} /// trailing\nfn main(){}').some((t) => t.docs),
    false,
  );
  const inc = compile('@!include(/lib)\n/// Main\nfn main(){}', new Map([['/lib', '/// stray']]));
  assert.equal(inc.ast!.children[0].docs, 'Main');
  assert.equal(symbols(model('unfinished', '/// Ready\nfn unfinished('))[0].docs, 'Ready');
});

test('repo modules, re-exports, aliases, members and variants use the declaring source', () => {
  const pkg = 'https://github.com/example/tools.git';
  const root = '@!repo(pkg, ' + pkg + ')\nuse pkg::twice as double;\nfn main() { let x = double(5) }';
  const src = '/// A module\nmod math;\nexport math::twice;';
  const math =
    '/// A function\nfn twice(n: Uint) = n + n;\n/// A struct\nstruct Point {\n/// A member\nx: Uint,\n}\nimpl Point {\n/// A method\nfn get(self) = self.x;\n}\n/// This is an enum\nenum Test {\n/// variant\nWow,\n}';
  const files = new Map([
    [pkg + '#/lib.mbr', src],
    [pkg + '#/math.mbr', math],
  ]);
  const b = compile(root, files);
  assert.equal(b.error, undefined);
  const main = model('entry', root);
  const models = new Map([...files].map(([p, t]) => [p, model(p, t)]));
  models.set('/main.mbr', main);
  const items = projectSymbols(models, '/main.mbr', b);
  const alias = definition(items, main, { lineNumber: 3, column: 21 });
  assert.equal(alias?.docs, 'A function');
  assert.equal(alias?.path, pkg + '#/math.mbr');
  assert.equal(alias?.line, 2);
  assert.equal(definition(items, main, { lineNumber: 2, column: 10 })?.docs, 'A function');
  assert.equal(items.find((s) => s.qualified === 'pkg::math::Point::x')?.docs, 'A member');
  assert.equal(items.find((s) => s.qualified === 'pkg::math::Point::get')?.docs, 'A method');
  assert.equal(items.find((s) => s.qualified === 'pkg::math::Test::Wow')?.docs, 'variant');
});

test('go to definition follows package-scoped aliases to editable files, even when two std versions coexist', () => {
  const entry = '/app/main.mbr';
  const source = 'fn main(){ let a = std::read(); let b = drivers::read(); let c = other::read() }';
  const driver = '@!repo(std, https://github.com/example/std, v1)\nfn read() = std::read()';
  const files = new Map([
    ['/ember.workspace.toml', `[workspace]
members=["app", "drivers", "std"]
[[dependency-overrides]]
git="https://github.com/example/std"
rev="master"
path="std"
[[dependency-overrides]]
git="https://github.com/example/drivers"
path="drivers"`],
    ['/app/ember.toml', `[dependencies]
std={git="https://github.com/example/std"}
other={git="https://github.com/example/std"}
drivers={git="https://github.com/example/drivers"}`],
    ['/std/lib.mbr', 'fn read() = 1'],
    ['/drivers/lib.mbr', driver],
    ['https://github.com/example/std.git@v1#/lib.mbr', 'fn read() = 2'],
  ]);
  const b = compile(source, files, undefined, entry);
  assert.ok(b.program, b.error?.message);
  const models = new Map([...files].filter(([p]) => p.endsWith('.mbr')).map(([p, t]) => [p, model(p, t)]));
  models.set(entry, model(entry, source));
  const items = projectSymbols(models, entry, b);
  for (const alias of ['std', 'other']) {
    const column = source.indexOf(alias + '::') + alias.length + 3;
    assert.equal(definition(items, models.get(entry)!, {lineNumber:1,column})?.path, '/std/lib.mbr');
  }
  const line = driver.split('\n')[1];
  assert.equal(definition(items, models.get('/drivers/lib.mbr')!,
    {lineNumber:2, column:line.lastIndexOf('read')+1})?.path, 'https://github.com/example/std.git@v1#/lib.mbr');
});

test('KDoc links navigate to source and leave quoted code, ordinary links and unresolved names alone', () => {
  const source = [
    '/// [n] [T] [other] [other<1>] [n.size] [unknown] [other](https://example.com) `[other]`',
    '/// ```ember',
    '/// [other]',
    '/// ```',
    'fn twice<T>(n: T) = n',
    'fn other() {}',
  ].join('\n');
  const items = symbols(model('lib', source));
  const md = documentation(items, items[0]);
  const links = Array.from(md.value.matchAll(/\(command:ember.openDocumentationTarget\?([^)]+)\)/g), (m) =>
    JSON.parse(decodeURIComponent(m[1])),
  );
  assert.deepEqual(links, [
    ['lib', 5, 13],
    ['lib', 5, 10],
    ['lib', 6, 4],
    ['lib', 6, 4],
    ['lib', 5, 13],
  ]);
  assert.ok(md.value.endsWith('[unknown] [other](https://example.com) `[other]`\n```ember\n[other]\n```'));
  assert.deepEqual(md.isTrusted, { enabledCommands: ['ember.openDocumentationTarget'] });
});

test('method documentation follows the checked receiver when two types share a name', () => {
  const src =
    'struct A;\nstruct B;\nimpl A {\n/// First\nfn value(self)=1;\n}\nimpl B {\n/// Second\nfn value(self)=2;\n}\nfn main(){ let a=A; let b=B;\na.value(); b.value(); }';
  const main = model('entry', src);
  const b = compile(src);
  assert.equal(b.error, undefined);
  const items = projectSymbols(new Map([['/main.mbr', main]]), '/main.mbr', b);
  assert.equal(definition(items, main, { lineNumber: 12, column: 3 })?.docs, 'First');
  assert.equal(definition(items, main, { lineNumber: 12, column: 14 })?.docs, 'Second');
});

test('repo copySlice docs skip TODOs and preserve the real declaration line', () => {
  const pkg = 'https://github.com/example/tools.git';
  const root = '@!repo(pkg, ' + pkg + ')\nuse pkg::copySlice;\nfn main() {}';
  const docs = 'Copies [src] to [dest].\nPanics if [dest.size] is less than [src.size].';
  const src = [
    '/// Copies [src] to [dest].',
    '// internal note',
    '/// Panics if [dest.size] is less than [src.size].',
    '// TODO Return a result when we have results :)',
    'fn copySlice<T>(src: &T, dest: &T) {}',
  ].join('\r\n');
  const key = pkg + '#/lib.mbr';
  const b = compile(root, new Map([[key, src]]));
  assert.equal(b.error, undefined);
  assert.ok(b.ast!.children.some(n => n.docs === docs));
  const main = model('entry', root);
  const items = projectSymbols(new Map([['/main.mbr', main], [key, model(key, src)]]), '/main.mbr', b);
  const s = definition(items, main, { lineNumber: 2, column: 10 });
  assert.equal(s?.docs, docs);
  assert.equal(s?.line, 5);
  assert.equal(s?.col, 4);
  const included = compile('@!include(/lib)\n// TODO\nfn main(){}', new Map([['/lib', '/// stray\n// skip']]));
  assert.equal(included.ast!.children[0].docs, undefined);
});

test('prefixes and balanced annotations keep docs on the symbol, without leaking past boundaries', () => {
  for (const prefix of ['inline ', 'newModifier inline ', '@stinky(...)\n', '@first\n@stinky(\n nested(")", 2)\n)\n// note\ninline ']) {
    const src = '/// Fruit\n// TODO\n' + prefix + 'fn banana() {}\nfn pear() {}';
    const items = symbols(model('lib', src));
    assert.deepEqual(items.map(s => [s.name, s.docs]), [['banana', 'Fruit'], ['pear', undefined]]);
    assert.equal(src.split('\n')[items[0].line - 1].slice(items[0].col - 1, items[0].col + 5), 'banana');
  }
  for (const gap of ['// note\n\n', '@first\n\n', '@first\n//// divider\n', 'call();\n']) {
    const src = '/// stray\n' + gap + 'fn banana() {}';
    assert.equal(symbols(model('lib', src))[0].docs, undefined);
  }
});

test('static and asm help only appears on Ember keywords', () => {
  const doc = model('main', 'static x: Uint = 42\nfn main() { asm(a = &x) { nop } }\n// static\n');
  assert.match(keywordHelp(doc, {lineNumber: 1, column: 1})!, /constant/);
  const asm = keywordHelp(doc, {lineNumber: 2, column: 13})!;
  assert.match(asm, /mov a, myStatic/);
  assert.match(asm, /mov a, \[myStatic\]/);
  assert.match(asm, /mov \[myStatic\], a/);
  assert.match(asm, /&myStatic/);
  assert.match(asm, /call Foo::bar/);
  assert.match(asm, /`self` pointer in A/);
  assert.equal(keywordHelp(doc, {lineNumber: 3, column: 4}), undefined);
});

test('standalone associated functions have a type-qualified outline entry', () => {
  const src = 'fn Vec<T>::get(self): T = self.items[0]';
  const fn = symbols(model('methods', src))[0];
  assert.deepEqual([fn.qualified, fn.col], ['Vec::get', 12]);
});
