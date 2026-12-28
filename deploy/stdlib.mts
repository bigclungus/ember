import { symbolTokens, functionName, declarationStart } from '../web/language.js';
import { execFileSync, spawnSync } from 'node:child_process';
import type { StdFile, StdSymbol } from '../web/ide-stdlib.js';

const repo = 'https://github.com/Centronias/ember-std.git';

// Use the same immutable tree for docs, locations and read-only source tabs.
// Never read the user's working tree or include tests in the published assets.
export function standardLibrary() {
  const dir = 'build/ember-std.git';
  const git = (...args: string[]) =>
    execFileSync('git', ['--git-dir', dir, ...args], { encoding: 'utf8' }).trimEnd();
  execFileSync('git', ['init', '--quiet', '--bare', dir]);
  const pin = process.env.EMBER_STD_REV;
  if (pin && !/^[a-f0-9]{40}$/.test(pin)) throw Error('Invalid EMBER_STD_REV');
  if (!pin || spawnSync('git', ['--git-dir', dir, 'cat-file', '-e', pin + '^{commit}']).status !== 0)
    git('fetch', '--quiet', '--depth=1', repo, pin || 'refs/heads/master');
  const revision = pin || git('rev-parse', 'FETCH_HEAD');
  const files: StdFile[] = [];
  for (const path of git('ls-tree', '-r', '--name-only', revision).split('\n')) {
    if (!/^(?:\w+\/)*\w+\.(mbr|ember)$/.test(path) || /^(tests|examples)\//.test(path)) continue;
    const source = execFileSync('git', ['--git-dir', dir, 'show', revision + ':' + path], { encoding: 'utf8' });
    files.push({ path, source, symbols: declarations(path, source) });
  }
  const all = files.flatMap(f => f.symbols);
  if (!all.length) throw Error('Empty Ember standard library');
  for (const file of files) {
    for (const match of file.source.matchAll(/^use (\w+)::\{([^}]+)\};?/gm)) {
      for (const name of match[2].split(',').map(n => n.trim())) {
        const parent = modulePath(file.path);
        const target = all.find(s => s.qualified === [parent, match[1], name].join('::'));
        if (target) target.aliases.push(parent + '::' + name);
      }
    }
  }
  return { revision, files };
}

function modulePath(path: string) {
  const stem = path.replace(/\.(mbr|ember)$/, '').replace(/\/mod$/, '');
  return stem === 'lib' ? 'std' : 'std::' + stem.replaceAll('/', '::');
}

// Track module and impl bodies separately from function bodies. This keeps
// local bindings out of suggestions even when the library is mid-edit.
export function declarations(path: string, source: string) {
  const symbols: StdSymbol[] = [];
  const scopes = [modulePath(path)];
  const tokens = symbolTokens(source);
  const lines = source.split('\n');
  let scope = '';
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i];
    if (t.kind === 'assembly') continue;
    if (t.text === '{') {
      scopes.push(scope);
      scope = '';
    } else if (t.text === '}' && scopes.length > 1) scopes.pop();
    else if (t.text === ';') scope = '';
    if (!scopes.every(Boolean) || t.kind !== 'keyword') continue;
    if (t.text === 'impl') {
      const header = lines[t.line - 1].slice(t.col - 1);
      scope = header.match(/^impl(?:<[^>]+>)?\s+([&*]?\w+)/)?.[1] ?? '';
      continue;
    }
    const kind = t.text;
    if (!['fn', 'mod', 'struct', 'typealias', 'enum', 'static'].includes(kind)) continue;
    const startName = i + (tokens[i + 1]?.text === 'mut' ? 2 : 1);
    const endName = kind === 'fn' ? functionName(tokens, startName) : startName;
    const receiver = endName === startName ? [] : [tokens[startName].text];
    const name = tokens[endName];
    if (name?.kind !== 'identifier') continue;
    if (kind === 'mod' && tokens[i + 2]?.text === '{') scope = name.text;
    const start = declarationStart(tokens, i);
    const header = lines[t.line - 1].slice((start.line === t.line ? start : t).col - 1);
    symbols.push({
      kind, name: name.text,
      detail: header.split(kind === 'typealias' ? /;/ : /[={;]/)[0].trim(),
      docs: t.docs ?? start.docs ?? '',
      qualified: [...scopes, ...receiver, name.text].join('::'),
      line: name.line, col: name.col, aliases: [],
    });
  }
  return symbols;
}
