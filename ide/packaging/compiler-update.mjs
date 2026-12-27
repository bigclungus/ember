// Run from a full, clean checkout of a trusted main commit. This only edits
// version metadata. The workflow publishes the resulting source commit.
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';

const git = (...args) => execFileSync('git', args, {encoding: 'utf8'}).trim();
const read = file => readFileSync(file, 'utf8');
const manifest = 'ide/Cargo.toml';
const compiler = 'compiler/Cargo.toml';
const notes = 'ide/CHANGELOG.md';
const versionLine = /^version\s*=\s*"(\d+\.\d+\.\d+)"\s*$/m;
function version(file) {
  const hit = read(file).match(versionLine);
  if (!hit) throw Error('Expected a stable package version in ' + file);
  return hit[1];
}
const ide = version(manifest);
const emberc = version(compiler);

// Compare to the last IDE bump, not HEAD^ or the most recent published
// release. This covers multi-commit pushes, reruns and concurrent builds.
if (git('rev-parse', '--is-shallow-repository') !== 'false') throw Error('Full Git history required');
const base = git('log','--first-parent','-1','--format=%H','-G','^version[[:space:]]*=', '--', manifest);
if (!base) throw Error('No IDE version baseline');
const changed = git('diff','--name-only',base,'HEAD','--',compiler,'compiler/src','compiler/build.rs');
if (changed) {
  const [major,minor,patch] = ide.split('.');
  const next = [major,minor,Number(patch) + 1].join('.');
  const title = '## ' + next;
  const changelog = read(notes);
  if (changelog.split('\n').includes(title) || !changelog.includes('## ' + ide + '\n')) {
    throw Error('Check the current and next versions in ' + notes);
  }

  const updates = new Map([
    [manifest, read(manifest).replace('version = "' + ide + '"','version = "' + next + '"')],
    [notes, changelog.replace('## ' + ide + '\n', title + '\n\n- Updates the embedded Ember compiler to the sources for emberc ' + emberc + ' at ' + git('rev-parse','--short=12','HEAD') + '.\n\n## ' + ide + '\n')],
  ]);
  if (updates.get(manifest) === read(manifest)) throw Error('IDE version was not updated');
  // Keep the three path-dependency locks consistent without changing registry
  // dependencies. Refuse unexpected formats before writing any files.
  for (const file of ['Cargo.lock', 'ide/Cargo.lock', 'next/Cargo.lock']) {
    let text = read(file);
    for (const [name, value] of [['ember-compiler', emberc], ['ember-ide', next]]) {
      if (name === 'ember-ide' && file !== 'ide/Cargo.lock') continue;
      const key = '[[package]]\nname = "' + name + '"\nversion = "';
      const parts = text.split(key);
      if (parts.length !== 2 || !/^\d+\.\d+\.\d+"\n/.test(parts[1])) throw Error('Check ' + name + ' in ' + file);
      text = parts[0] + key + value + parts[1].slice(parts[1].indexOf('"'));
    }
    updates.set(file, text);
  }
  for (const [file, text] of updates) if (text !== read(file)) writeFileSync(file, text);
}
console.log(version(manifest));
