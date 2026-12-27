import { boardPath, boardText, legacyBoardKey, legacyBoardPath, parseBoard, starter } from './board.js';
import { Op, request, toml } from './toolchain.js';
import { readSetting } from './program-storage.js';

export const isAsm = (p: string) => /\.(asm|emberasm|s)$/i.test(p);
export const isConfig = (p: string) => /\/ember\.(workspace\.toml|toml|lock)$/.test(p);
export const supported = (p: string) => isConfig(p) || isAsm(p) || /\.(ember|mbr|ts)$/i.test(p);
export const manifestTemplate = `[dependencies]
# std = { git = "https://github.com/Centronias/ember-std", rev = "master" }
# drivers = { path = "./drivers" }
`;

export function configPaths(entry: string) {
  const dir = entry.slice(0, entry.lastIndexOf('/') + 1) || '/';
  return { manifest: dir + 'ember.toml', lock: dir + 'ember.lock' };
}

export function readLock(text?: string) {
  if (text === undefined) return new Map<string, string>();
  const data = toml<{ commits: Record<string, string> }>(Op.ReadLock, text);
  return new Map(Object.entries(data.commits));
}

export function writeLock(commits: Map<string, string>) {
  return toml<string>(Op.WriteToml, JSON.stringify({ version: 1, commits: Object.fromEntries(commits) }));
}

export const storageKey = 'ember.ide.project.v1';
export type Project = {
  version?: 2;
  name?: string;
  entry?: string;
  files: [string, string][];
  active: string;
  tabs: string[];
  breakpoints: [string, number[]][];
};
type BrowserStorage = Pick<Storage, 'getItem' | 'setItem'>;

// The hardware document is a workspace file, but never a compiler input.
// Only old browser snapshots inherit the previously global board setting.
export function projectBoard(project: Project, browser?: BrowserStorage) {
  let text = project.files.find(([path]) => path === boardPath)?.[1];
  if (text === undefined) {
    const legacy = project.files.find(([path]) => path === legacyBoardPath)?.[1];
    if (legacy !== undefined) text = boardText(parseBoard(legacy));
  }
  if (text === undefined && browser && !project.version && project.files.length) {
    const old = browser.getItem(legacyBoardKey);
    if (old) {
      try {
        text = boardText(parseBoard(old));
      } catch {
        // A corrupt legacy setting must not block access to the user's code.
      }
    }
  }
  // Keep an invalid board.toml editable without installing stale hardware.
  try {
    return { text, board: text === undefined ? undefined : parseBoard(text) };
  } catch {
    return { text, board: undefined };
  }
}

// Keep the originals available even if an IDE workspace already exists.
export function playgroundFiles(storage: BrowserStorage) {
  const files = new Map<string, string>();
  const main = readSetting(storage, 'source');
  if (main !== null) files.set('/main.mbr', main);
  try {
    const stored = JSON.parse(readSetting(storage, 'files') ?? '[]');
    if (Array.isArray(stored)) {
      for (const pair of stored) {
        if (!Array.isArray(pair)) continue;
        const [path, text] = pair;
        if (typeof path === 'string' && path.startsWith('/') && !files.has(path) && typeof text === 'string')
          files.set(path, text);
      }
    }
  } catch {
    // A corrupt file list should not prevent recovery of the other drafts.
  }
  for (let i = 1; i <= 4; i++) {
    const slot = readSetting(storage, 'program.' + i);
    if (slot !== null) files.set(availablePath(files, '/slot-' + i + '.asm'), slot);
  }
  const draft = readSetting(storage, 'program.draft');
  const asm = availablePath(files, '/sum.asm');
  if (draft !== null) files.set(asm, draft);
  return { files, asm };
}

export function availablePath(files: { has(path: string): boolean }, path: string) {
  if (!files.has(path)) return path;
  const dot = path.lastIndexOf('.');
  const stem = dot > path.lastIndexOf('/') ? path.slice(0, dot) : path;
  let i = 1;
  while (files.has(stem + '-' + i + path.slice(stem.length))) i++;
  return stem + '-' + i + path.slice(stem.length);
}

// A fork gets its own storage slot. The default workspace and other open tabs
// keep writing to their original keys, even after a guest leaves a live room.
const forkPrefix = storageKey + '.fork.';
export const defaultWorkspace = 'Browser workspace';
export const projectKey = (id: string) => id ? forkPrefix + id : storageKey;
type ForkStorage = BrowserStorage & Pick<Storage, 'key' | 'length'>;

export function localWorkspaces(storage: ForkStorage) {
  const forks: { id: string; name: string }[] = [];
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i);
    if (!key?.startsWith(forkPrefix)) continue;
    const id = key.slice(forkPrefix.length);
    if (!/^[a-f0-9]{32}$/.test(id)) continue;
    try {
      const { name } = browserProject(storage, id);
      if (typeof name === 'string' && name) forks.push({ id, name });
    } catch {
      // A corrupt entry must not prevent access to the other workspaces.
    }
  }
  return [{ id: '', name: defaultWorkspace }, ...forks.sort((a,b) => a.name.localeCompare(b.name))];
}

export function createFork(storage: ForkStorage, title: string, project: Project) {
  const name = title.trim();
  if (!name || name.length > 64) throw Error('Enter a workspace name of up to 64 characters.');
  if (localWorkspaces(storage).some(w => w.name.toLowerCase() === name.toLowerCase()))
    throw Error('That name is already in use. Choose another name.');
  const id = crypto.randomUUID().replaceAll('-', '');
  const key = projectKey(id);
  if (storage.getItem(key) !== null) throw Error('Please try creating the fork again.');
  // One atomic write. No room state changes until this succeeds.
  storage.setItem(key, JSON.stringify({ ...project, version: 2, name }));
  return id;
}

export function browserProject(storage: BrowserStorage, id = ''): Project {
  const raw = storage.getItem(projectKey(id));
  if (!raw && id) throw Error('This fork is not saved in this browser. Choose a workspace in Explorer.');
  if (raw) {
    const project: Project = JSON.parse(raw);
    if (
      !Array.isArray(project.tabs) ||
      !Array.isArray(project.breakpoints) ||
      !project.breakpoints.every(
        (b) =>
          Array.isArray(b) && typeof b[0] === 'string' && Array.isArray(b[1]) && b[1].every(Number.isInteger),
      ) ||
      !Array.isArray(project.files) ||
      !project.files.every((p) => Array.isArray(p) && typeof p[0] === 'string' && typeof p[1] === 'string')
    )
      throw Error('Invalid saved workspace');
    return project;
  }
  const { files: legacy, asm } = playgroundFiles(storage);
  const files = new Map<string, string>();
  const main = legacy.get('/main.mbr');
  files.set(
    '/main.mbr',
    main ??
      `// Starter board. GPIO pin 0 lights up when factorial returns 120.
fn displayCells(): *Word = 0xE1010 as *Word
fn gpio(): *Word = 0xE2000 as *Word

fn factorial(n: Uint): Uint {
  if n <= 1 {
    1
  } else {
    n * factorial(n - 1)
  }
}

fn main() {
  let result = factorial(5)
  let pins = gpio()
  pins[2] = 1 // Configure pin 0 as an output
  pins[1] = (result == 120) as Word
  let display = displayCells()

  let message = "Hello, Ember!"
  let i = 0
  while i < message.size {
    display[i] = message[i] as Uint as Word
    i = i + 1
  }
}
`,
  );
  for (const [path, text] of legacy) if (!files.has(path)) files.set(path, text);
  files.set(
    asm,
    legacy.get(asm) ??
      `; Sum 5 + 4 + 3 + 2 + 1 and store it at address 100
@pp:define count, 5

mov a, %count
mov b, 0

loop:
  add b, a
  sub a, 1
  cmp a, 0
  jgt loop

mov [100], b
halt
`,
  );
  const welcome: Project = { files: [...files], active: '/main.mbr', tabs: ['/main.mbr', asm], breakpoints: [] };
  const migrated = projectBoard(welcome, storage);
  if (migrated.text !== undefined || main === undefined)
    welcome.files.push([boardPath, migrated.text ?? boardText(starter())]);
  return welcome;
}

type Directory = FileSystemDirectoryHandle & {
  values(): AsyncIterableIterator<FileSystemDirectoryHandle | FileSystemFileHandle>;
};
export const picker = () =>
  (
    window as Window & {
      showDirectoryPicker?: () => Promise<FileSystemDirectoryHandle>;
    }
  ).showDirectoryPicker?.bind(window);

export async function readFolder(root: FileSystemDirectoryHandle) {
  const files = new Map<string, string>();
  let bytes = 0,
    count = 0;
  async function walk(dir: FileSystemDirectoryHandle, prefix: string, depth: number) {
    for await (const item of (dir as Directory).values()) {
      if (++count > 5000 || depth > 32) throw Error('Select a smaller project folder.');
      if (item.name.startsWith('.') || ['node_modules', 'target', 'dist', 'build'].includes(item.name))
        continue;
      const path = prefix + '/' + item.name;
      if (item.kind === 'directory') await walk(item, path, depth + 1);
      else if (path === boardPath || path === legacyBoardPath || supported(path)) {
        const f = await item.getFile();
        bytes += f.size;
        if (bytes > 8_000_000 || f.size > 1_000_000 || files.size >= 512)
          throw Error('Select a smaller project folder.');
        files.set(path, await readText(f));
      }
    }
  }
  await walk(root, '', 0);
  return files;
}

export async function readText(file: File) {
  if (file.size > 1_000_000) throw Error('File exceeds 1 MB.');
  return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(await file.arrayBuffer());
}

// Only write on a direct save. Never replace a file that appeared or changed
// since the folder was opened, even when a new path differs only in case.
export async function checkLocal(root: FileSystemDirectoryHandle, name: string, expected?: string) {
  try {
    const handle = await root.getFileHandle(name);
    if (expected === undefined || (await readText(await handle.getFile())) !== expected)
      throw Error(name + ' changed on disk. Download your edit before reopening the folder.');
    return handle;
  } catch (e) {
    if (!(e instanceof DOMException && e.name === 'NotFoundError' && expected === undefined)) throw e;
  }
}

export async function saveLocal(
  root: FileSystemDirectoryHandle,
  path: string,
  expected: string | undefined,
  text: string,
) {
  const parts = path.slice(1).split('/');
  if (
    !path.startsWith('/') ||
    (path !== boardPath && !supported(path)) ||
    parts.some((p) => !p || p.startsWith('.') || /[\\\0]/.test(p))
  )
    throw Error('Invalid local source path.');
  const name = parts.pop()!;
  let dir = root;
  for (const part of parts) dir = await dir.getDirectoryHandle(part, { create: expected === undefined });
  const handle = (await checkLocal(dir, name, expected)) ?? await dir.getFileHandle(name, { create: true });
  const stream = await handle.createWritable();
  try {
    await stream.write(text);
    await stream.close();
  } catch (e) {
    await stream.abort().catch(() => {});
    throw e;
  }
}

// A folder may be the parent of several independent Ember projects.
// Prefer the nearest conventional entry, independent of OS traversal order.
const entryNames = ['main.mbr', 'main.ember', 'lib.mbr', 'lib.ember'];

export function memberEntries(paths: Iterable<string>, members: string[]) {
  const files = new Set(paths);
  return members.flatMap(dir => entryNames.map(file => '/' + dir + '/' + file).filter(path => files.has(path)));
}

export function workspaceTemplate(paths: Iterable<string>) {
  const dirs = new Set<string>(), apps = new Set<string>();
  for (const path of paths) {
    const dir = path.slice(1, path.lastIndexOf('/'));
    if (!path.startsWith('/') || !dir || !request<boolean>(Op.ValidPath, '/' + dir)) continue;
    const name = path.split('/').at(-1)!;
    if (!entryNames.includes(name)) continue;
    dirs.add(dir);
    if (name.startsWith('main.')) apps.add(dir);
  }
  const members = [...dirs].sort((a,b) => Number(apps.has(b)) - Number(apps.has(a)) || a.localeCompare(b));
  if (!members.length) members.push('app', 'std');
  return `[workspace]
members = ${'[' + members.map(dir => JSON.stringify(dir)).join(', ') + ']'}

# Redirect Git dependencies to an editable member. Omit rev to match every revision.
# [[dependency-overrides]]
# git = "https://github.com/Centronias/ember-std"
# rev = "master"
# path = "./std"
`;
}

export function primaryEntry(paths: Iterable<string>, members: string[] = []) {
  const candidates = [...paths].filter(p => p.startsWith('/') && /\.(mbr|ember)$/i.test(p));
  const member = memberEntries(candidates, members)[0];
  if (member) return member;
  const priority = (p: string) => {
    const parts = p.split('/');
    const rank = entryNames.indexOf(parts.at(-1)!);
    return rank < 0 ? Infinity : parts.length * 4 + rank;
  };
  candidates.sort((a, b) => priority(a) - priority(b) || a.localeCompare(b));
  return candidates[0] ?? '';
}
