import { test } from 'node:test';
import assert from 'node:assert/strict';
import { tomlHints, tomlHelp } from './ide-toml.js';

const workspace = '/ember.workspace.toml', project = '/sandbox/ember.toml', board = '/board.toml';
const paths = ['/std/lib.mbr', '/sandbox/main.mbr', '/sandbox/drivers/lib.ember', '/counter.ts', 'https://github.com/org/repo#/lib.mbr'];
function hints(file: string, text: string) {
  const lines = text.replace('|', '').split('\n');
  const prefix = text.split('|')[0].split('\n');
  const row = prefix.length - 1, col = prefix[row].length;
  const { items, from, to } = tomlHints(file, lines, row, col, paths);
  assert.ok(from <= col && col <= to);
  return {
    labels: items.map(item => item.label),
    accept(label: string) {
      const item = items.find(item => item.label === label);
      assert.ok(item, 'Missing ' + label);
      return lines[row].slice(0, from) + item.insertText + lines[row].slice(to);
    },
    help: tomlHelp(file, lines, row, col),
  };
}

test('workspace completion handles partial headers, repeated rules, members and override paths', () => {
  assert.equal(hints(workspace, '[[dep|]]').accept('[[dependency-overrides]]'), '[[dependency-overrides]]');
  assert.equal(hints(workspace, '[workspace]\nme|mbers = []').accept('members'), 'members = []');
  const members = '[workspace]\nmembers = [\n  "sandbox",\n  "s|t"\n]';
  assert.ok(!hints(workspace, members).labels.includes('sandbox'));
  assert.equal(hints(workspace, members).accept('std'), '  "std"');
  const rule = '[workspace]\nmembers = ["sandbox", "std"]\n[[dependency-overrides]]\ngit = "https://github.com/a/b"\n';
  assert.deepEqual(hints(workspace, rule + 'p|').labels, ['rev', 'path']);
  assert.deepEqual(hints(workspace, rule + 'path = |').labels, ['./std']);
  assert.equal(hints(workspace, rule + 'path = "|').accept('./std'), 'path = "./std"');
  assert.ok(hints(workspace, rule + '[[dependency-overrides]]\n|').labels.includes('git'));
  assert.match(hints(workspace, rule + 'r|ev = "v1"').help!, /Omit rev/);
  assert.deepEqual(hints(workspace, rule + '# path = "|').labels, []);
});

test('manifest completion respects path versus git, aliases and the declaring directory', () => {
  const deps = '[dependencies]\nstd = ';
  assert.equal(hints(project, '[dependencies]\n|').accept('path dependency'), '${1:alias} = { path = "./${2:lib}" }');
  assert.equal(hints(project, '[dep|').accept('[dependencies]'), '[dependencies]');
  assert.ok(hints(project, deps + '|').accept('git dependency').includes('https://github.com/'));
  assert.deepEqual(hints(project, deps + '{ git = "https://github.com/a/b", | }').labels, ['rev']);
  assert.deepEqual(hints(project, deps + '{ path = "./drivers", | }').labels, []);
  assert.deepEqual(hints(project, deps + '{ path = "|').labels, ['./drivers']);
  assert.equal(hints(project, deps + '{ rev = "HE|", git = "url" }').accept('HEAD'), 'std = { rev = "HEAD", git = "url" }');
  assert.match(hints(project, deps + '{ g|it = "url" }').help!, /GitHub/);
  assert.deepEqual(hints(project, '[dependencies.std]\nrev = "master"\ng|').labels, ['git']);
  assert.match(hints('/ember.lock', '[co|mmits]').help!, /pins/);
});

test('board hints scope fields to each node or bank and suggest available wiring', () => {
  const banks = '[[banks]]\nname = "vram"\n';
  assert.equal(hints(board, banks + 'policy = |').accept('priority'), 'policy = "priority"');
  assert.deepEqual(hints(board, banks + 'lanes = |').labels, ['1', '2']);
  const node = banks + '[[nodes]]\n';
  assert.equal(hints(board, node + 'source = |').accept('/counter.ts'), 'source = "/counter.ts"');
  assert.equal(hints(board, node + '[nodes.ports]\nvram = |').accept('vram'), 'vram = "vram"');
  assert.equal(hints(board, node + 'ports = { vram = "|" }').accept('vram'), 'ports = { vram = "vram" }');
  assert.match(hints(board, node + 'i|rq = 256').help!, /polling/);
  assert.ok(!hints(board, node + '|').labels.includes('lanes'));
});
