import { lex } from '../web/language.js';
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
    for (const match of file.source.matchAll(/^use (\w+)::\{([^}]+)\};/gm)) {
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
  const docs = new Map(lex(source, [], true).filter(t => t.docs).map(t => [t.line, t.docs!]));
  for (const [i, raw] of source.split('\n').entries()) {
    const line = raw.trim();
    if (line.startsWith('//')) continue;
    const code = line.replace(/"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'/g, '""').split('//')[0];
    const decl = code.match(/^(?:(?:asm|infix)\s+)*(fn|mod|struct|typealias|enum|static)\s+(?:mut\s+)?(\w+)/);
    const impl = code.match(/^impl(?:<[^>]+>)?\s+([&*]?\w+)/);
    if (decl && scopes.every(Boolean)) {
      const [, kind, name] = decl;
      const detail = code.split(kind === 'typealias' ? /;/ : /[={;]/)[0].trim();
      symbols.push({
        kind, name, detail, docs: docs.get(i + 1) ?? '', qualified: [...scopes, name].join('::'),
        line: i + 1, col: raw.indexOf(line) + decl[0].length - name.length + 1, aliases: [],
      });
    }
    let scope = impl?.[1] ?? (decl?.[1] === 'mod' ? decl[2] : '');
    for (const brace of code.match(/[{}]/g) ?? []) {
      if (brace === '{') { scopes.push(scope); scope = ''; }
      else if (scopes.length > 1) scopes.pop();
    }
  }
  return symbols;
}
