import { unzipSync, zipSync } from 'fflate';

export type Workspace = {
  files: Record<string, string>;
  active: string;
  entry: string;
  dirs: string[];
  tabs: string[];
  breaks?: [string,number][];
};

// Earlier snapshots remain read-only, including when this tab saves a migrated copy.
const currentKey = 'ember.ide.next.v1';
const legacyKey = 'ember.ide.project.v1';
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
export const maxFiles = 1024, maxBytes = 16_000_000;
const ignored = (part: string) =>
  part.startsWith('.') || ['target', 'node_modules', 'dist', 'build', 'obj_dir'].includes(part);
const software = (name: string) => /\.(mbr|ember|s|asm|emberasm)$/i.test(name);
const rtl = (name: string) => /\.(v|sv|vh|svh|mem|hex|binmem)$/.test(name);
// Match the native RTL collector, including its eight levels of subdirectories.
function supported(name: string) {
  if (rtl(name)) {
    const parts = name.split('/');
    return parts.length <= 9 && !parts.some(ignored);
  }
  return software(name) || /\.ts$/i.test(name) ||
    /(^|\/)(board\.toml|board\.json|fpga\.toml|ember\.toml|ember\.workspace\.toml|ember\.lock)$/.test(name);
}

export function firstSource(paths: string[]) {
  return paths.find(path => /\.(sv|v)$/.test(path)) ?? paths[0] ?? '';
}

function checkPath(path: string) {
  const parts = path.split('/');
  if (encoder.encode(path).length > 1024 || parts.length > 32 ||
      parts.some(part => !part || /^\.|[ .]$|[\\:?*"|<>\p{Cc}]/u.test(part) ||
        /^(nul|prn|aux|con|com\d|lpt\d)(\.|$)/i.test(part)))
    throw Error('Invalid workspace path: ' + path);
}

// Enforce the desktop limits before allocating data for ZIP entries or reading disk files.
class Snapshot {
  files: Record<string, string> = Object.create(null);
  dirs = new Set<string>();
  private names = new Set<string>();
  private bytes = 0;
  private count = 0;
  private rtlCount = 0;

  folder(path: string) {
    checkPath(path);
    let dir = '';
    for (const part of path.split('/')) {
      dir = dir ? dir + '/' + part : part;
      if (this.dirs.has(dir)) continue;
      this.reserve(dir);
      this.dirs.add(dir);
    }
  }

  private reserve(path: string) {
    const name = path.toLowerCase();
    if (this.names.has(name)) throw Error('Conflicting workspace paths: ' + path);
    this.names.add(name);
    if (this.names.size > 5000) throw Error('Select a smaller workspace.');
  }

  file(path: string, bytes: number) {
    checkPath(path);
    if (!supported(path)) throw Error('Unsupported project file: ' + path);
    if (path.includes('/')) this.folder(path.slice(0, path.lastIndexOf('/')));
    this.reserve(path);
    if (rtl(path) && (bytes > 4 * 1024 * 1024 || ++this.rtlCount > 300))
      throw Error('Select a smaller RTL project (300 files, 4 MiB per RTL file).');
    if ((this.bytes += bytes) > maxBytes || ++this.count > maxFiles)
      throw Error('Select a smaller project (1024 files, 16 MB total).');
  }

  async read(path: string, file: File) {
    this.file(path, file.size);
    this.files[path] = decoder.decode(await file.arrayBuffer());
  }

  workspace(previous?: Workspace): Workspace {
    const files = this.files;
    const paths = Object.keys(files).sort();
    const priority = (path: string) => {
      const parts = path.split('/');
      const rank = ['main.mbr', 'main.ember', 'lib.mbr', 'lib.ember'].indexOf(parts.at(-1)!);
      return rank < 0 ? Infinity : parts.length * 4 + rank;
    };
    const entry = previous && software(previous.entry) && Object.hasOwn(files, previous.entry) ? previous.entry :
      paths.filter(p => /\.(mbr|ember)$/i.test(p)).sort((a, b) => priority(a) - priority(b))[0] ??
      paths.find(p => /\.(s|asm|emberasm)$/i.test(p)) ?? '';
    const active = previous && (!previous.active || Object.hasOwn(files, previous.active)) ?
      previous.active : entry || firstSource(paths);
    const tabs = new Set(previous?.tabs.filter(p => Object.hasOwn(files, p)));
    if (active) tabs.add(active);
    const breaks = previous?.breaks?.filter(([path,line])=>
      (Object.hasOwn(files,path)||path==='<assembly>') && Number.isInteger(line) && line>0 && line<=0xffffffff);
    return { files, entry, active, dirs: [...this.dirs].sort(), tabs: [...tabs], ...(breaks?{breaks}:{}) };
  }
}

export function validated(state: Workspace) {
  if (!state || !state.files || typeof state.files !== 'object' || Array.isArray(state.files) ||
      typeof state.active !== 'string' || typeof state.entry !== 'string' ||
      !Array.isArray(state.tabs) || !Array.isArray(state.dirs) ||
      [...state.tabs, ...state.dirs].some(p => typeof p !== 'string'))
    throw Error('Invalid workspace data.');
  const snapshot = new Snapshot();
  for (const dir of state.dirs) snapshot.folder(dir);
  for (const [path, text] of Object.entries(state.files)) {
    if (typeof text !== 'string') throw Error('Invalid file contents: ' + path);
    snapshot.file(path, encoder.encode(text).length);
    snapshot.files[path] = text;
  }
  return snapshot.workspace(state);
}

// Earlier snapshots used slash-prefixed paths, an array of file pairs and
// breakpoints grouped by file. Validate each path before adding it to the map
// so a duplicate or conflicting file cannot replace another one on import.
function migrate(raw: string): Workspace {
  const project = JSON.parse(raw);
  const relative = (path: unknown) => {
    if (typeof path !== 'string') throw Error('Invalid saved workspace path.');
    return path.replace(/^\//, '');
  };
  if (!Array.isArray(project?.files) || !Array.isArray(project.tabs) || !Array.isArray(project.breakpoints))
    throw Error('Invalid saved workspace.');
  const snapshot = new Snapshot();
  for (const pair of project.files) {
    if (!Array.isArray(pair) || typeof pair[1] !== 'string') throw Error('Invalid saved file.');
    const path = relative(pair[0]);
    snapshot.file(path, encoder.encode(pair[1]).length);
    snapshot.files[path] = pair[1];
  }
  const breaks: [string, number][] = [];
  for (const point of project.breakpoints) {
    if (!Array.isArray(point) || !Array.isArray(point[1])) continue;
    const path = relative(point[0]);
    for (const line of point[1]) breaks.push([path, line]);
  }
  return snapshot.workspace({
    files: snapshot.files, dirs: [], breaks, active: relative(project.active ?? ''),
    entry: relative(project.entry ?? ''), tabs: project.tabs.map(relative),
  });
}

// Before browser workspaces, the editor stored the source and assembly slots
// separately. Only consult these for an absent default workspace, never a fork.
function playground(): Workspace | null {
  const read = (key: string) => localStorage.getItem('ember.' + key) ?? localStorage.getItem('toy-cpu.' + key);
  const snapshot = new Snapshot();
  function add(path: string, contents: string | null) {
    if (contents === null) return;
    const dot = path.lastIndexOf('.');
    let name = path;
    for (let n = 1; Object.hasOwn(snapshot.files, name); n++)
      name = path.slice(0, dot) + '-' + n + path.slice(dot);
    snapshot.file(name, encoder.encode(contents).length);
    snapshot.files[name] = contents;
  }
  add('main.mbr', read('source'));
  let files: unknown;
  try { files = JSON.parse(read('files') ?? '[]'); }
  catch { /* Unreadable file lists must not prevent recovering other drafts. */ }
  if (Array.isArray(files)) for (const pair of files) {
    if (Array.isArray(pair) && typeof pair[0] === 'string' && pair[0].startsWith('/') && typeof pair[1] === 'string')
      add(pair[0].slice(1), pair[1]);
  }
  for (let i = 1; i <= 4; i++) add('slot-' + i + '.asm', read('program.' + i));
  add('sum.asm', read('program.draft'));
  return Object.keys(snapshot.files).length ? snapshot.workspace() : null;
}

// A fork gets a new slot in one write. A quota error leaves the guest session intact.
export function fork(state: Workspace): string {
  const id = crypto.randomUUID().replaceAll('-', '');
  const suffix = '.fork.' + id;
  if (localStorage.getItem(currentKey + suffix) !== null || localStorage.getItem(legacyKey + suffix) !== null)
    throw Error('Please try creating the fork again.');
  localStorage.setItem(currentKey + suffix, JSON.stringify(validated(state)));
  return '#local=' + id;
}

// Bind the storage slot once per page. A hash change while a save is pending
// must never redirect a write to a different workspace or persist guest data.
export function workspaceStorage(hash: string) {
  const guest = hash.startsWith('#share=');
  const id = /^#local=([0-9a-f]{32})$/.exec(hash)?.[1];
  const invalid = hash.startsWith('#local=') && !id;
  const suffix = id ? '.fork.' + id : '';
  const key = currentKey + suffix;
  let lastRead: string | null | undefined;

  function loadLegacy(): Workspace | null {
    if (guest) return null;
    if (invalid) throw Error('Invalid local workspace link.');
    const raw = localStorage.getItem(legacyKey + suffix);
    if (raw !== null) return migrate(raw);
    return id ? null : playground();
  }

  function load(): Workspace | null {
    if (guest) return null;
    if (invalid) throw Error('Invalid local workspace link.');
    const raw = localStorage.getItem(key);
    const result = raw === null ? loadLegacy() : validated(JSON.parse(raw));
    if (!result && id) throw Error('This fork is not saved in this browser.');
    lastRead = raw;
    return result;
  }

  function save(state: Workspace): void {
    if (guest) return;
    const raw = JSON.stringify(validated(state));
    if (lastRead === undefined || localStorage.getItem(key) !== lastRead)
      throw Error('Another tab changed this workspace. Export a ZIP before reloading.');
    if (raw !== lastRead) localStorage.setItem(key, raw);
    lastRead = raw;
  }

  function listLocalWorkspaces(): {hash: string, name: string}[] {
    if (guest) return [];
    const ids = new Set<string>();
    for (let i = 0; i < localStorage.length; i++) {
      const match = /^ember\.ide\.(?:next|project)\.v1\.fork\.([0-9a-f]{32})$/.exec(localStorage.key(i) ?? '');
      if (match) ids.add(match[1]);
    }
    const forks = [...ids].map(id => {
      let name = 'Fork ' + id.slice(0, 8);
      try {
        const raw = localStorage.getItem(legacyKey + '.fork.' + id);
        const title = raw && JSON.parse(raw)?.name;
        if (typeof title === 'string' && title) name = title;
      } catch { /* A damaged old snapshot should not hide a newer fork. */ }
      return { hash: '#local=' + id, name };
    });
    return [{hash:'', name:'Browser workspace'}, ...forks.sort((a,b) => a.name.localeCompare(b.name))];
  }

  return { load, loadLegacy, save, listLocalWorkspaces };
}

export const { load, loadLegacy, save, listLocalWorkspaces } = workspaceStorage(globalThis.location?.hash ?? '');

export function archive(state: Workspace) {
  const { dirs, files } = validated(state);
  const entries: Record<string, Uint8Array> = Object.create(null);
  for (const dir of dirs) entries[dir + '/'] = new Uint8Array();
  for (const [name, text] of Object.entries(files)) entries[name] = encoder.encode(text);
  return zipSync(entries, { level: 6 });
}

export function unpack(data: Uint8Array): Workspace {
  const snapshot = new Snapshot();
  const sizes = new Map<string, number>();
  let entries = 0;
  const files = unzipSync(data, {
    filter({ name, size, originalSize, compression }) {
      if (++entries > 5000) throw Error('Too many ZIP entries.');
      if (name.endsWith('/')) {
        snapshot.folder(name.slice(0, -1));
        return false;
      }
      if (!supported(name)) return false;
      if (!compression && size !== originalSize) throw Error('Invalid ZIP entry size.');
      snapshot.file(name, originalSize);
      sizes.set(name, originalSize);
      return true;
    },
  });
  for (const [path, bytes] of Object.entries(files)) {
    if (bytes.length !== sizes.get(path)) throw Error('Truncated ZIP entry: ' + path);
    snapshot.files[path] = decoder.decode(bytes);
  }
  return snapshot.workspace();
}

export function downloadZip(state: Workspace) {
  const link = document.createElement('a');
  const blob = new Blob([new Uint8Array(archive(state))], { type: 'application/zip' });
  link.href = URL.createObjectURL(blob);
  link.download = 'ember-workspace.zip';
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 30_000);
}

function choose(directory: boolean): Promise<File[]> {
  return new Promise(resolve => {
    const input = document.createElement('input');
    input.type = 'file';
    if (directory) input.webkitdirectory = true;
    else input.accept = '.zip,application/zip';
    input.onchange = () => resolve(Array.from(input.files ?? []));
    input.oncancel = () => resolve([]);
    input.click();
  });
}

export async function openZip(): Promise<Workspace | null> {
  const [file] = await choose(false);
  if (!file) return null;
  if (file.size > 16_000_000) throw Error('ZIP exceeds 16 MB.');
  return unpack(new Uint8Array(await file.arrayBuffer()));
}

type Directory = {
  values(): AsyncIterableIterator<FileSystemFileHandle | FileSystemDirectoryHandle>;
};

export async function readFolder(root: FileSystemDirectoryHandle): Promise<Workspace> {
  const snapshot = new Snapshot();
  let count = 0;
  async function walk(folder: FileSystemDirectoryHandle, prefix: string) {
    for await (const item of (folder as unknown as Directory).values()) {
      if (++count > 5000) throw Error('Select a smaller folder.');
      if (ignored(item.name)) continue;
      const path = prefix + item.name;
      if (item.kind === 'directory') {
        snapshot.folder(path);
        await walk(item, path + '/');
      } else if (supported(path)) {
        await snapshot.read(path, await item.getFile());
      }
    }
  }
  await walk(root, '');
  return snapshot.workspace();
}

export async function openFolder(): Promise<Workspace | null> {
  const picker = (window as Window & {
    showDirectoryPicker?: () => Promise<FileSystemDirectoryHandle>;
  }).showDirectoryPicker;
  if (picker) {
    try {
      return await readFolder(await picker.call(window));
    } catch (e) {
      if (e instanceof DOMException && e.name === 'AbortError') return null;
      throw e;
    }
  }
  // File-list fallback lacks directory handles, so empty folders are unavailable here.
  const files = await choose(true);
  if (!files.length) return null;
  if (files.length > 5000) throw Error('Select a smaller folder.');
  const snapshot = new Snapshot();
  for (const file of files) {
    const parts = file.webkitRelativePath.split('/').slice(1);
    const path = parts.join('/');
    if (parts.some(ignored) || !supported(path)) continue;
    await snapshot.read(path, file);
  }
  return snapshot.workspace();
}
