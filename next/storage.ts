import { unzipSync, zipSync } from 'fflate';

export type Workspace = {
  files: Record<string, string>;
  active: string;
  entry: string;
  dirs: string[];
  tabs: string[];
  breaks?: [string,number][];
};

// Nothing in this module reads the original IDE's workspace or stores disk handles.
const key = 'ember.ide.next.v1';
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
const supported = (name: string) =>
  /\.(mbr|ember|ts|s|asm|emberasm)$/i.test(name) ||
  /(^|\/)(board\.toml|board\.json|ember\.toml|ember\.workspace\.toml|ember\.lock)$/.test(name);
const ignored = (part: string) =>
  part.startsWith('.') || ['target', 'node_modules', 'dist', 'build'].includes(part);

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
    if (bytes > 1_000_000 || (this.bytes += bytes) > 8_000_000 || ++this.count > 512)
      throw Error('Select a smaller project (512 files, 1 MB per file, 8 MB total).');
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
    const entry = previous && Object.hasOwn(files, previous.entry) ? previous.entry :
      paths.filter(p => /\.(mbr|ember)$/i.test(p)).sort((a, b) => priority(a) - priority(b))[0] ??
      paths.find(p => /\.(s|asm|emberasm)$/i.test(p)) ?? '';
    const active = previous && (!previous.active || Object.hasOwn(files, previous.active)) ?
      previous.active : entry || paths[0] || '';
    const tabs = new Set(previous?.tabs.filter(p => Object.hasOwn(files, p)));
    if (active) tabs.add(active);
    const breaks = previous?.breaks?.filter(([path,line])=>
      (Object.hasOwn(files,path)||path==='<assembly>') && Number.isSafeInteger(line) && line>0);
    return { files, entry, active, dirs: [...this.dirs].sort(), tabs: [...tabs], ...(breaks?{breaks}:{}) };
  }
}

function validated(state: Workspace) {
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

let lastRead: string | null | undefined;

export function load(): Workspace | null {
  const raw = localStorage.getItem(key);
  const result = raw === null ? null : validated(JSON.parse(raw));
  lastRead = raw;
  return result;
}

export function save(state: Workspace): void {
  const raw = JSON.stringify(validated(state));
  if (lastRead !== undefined && localStorage.getItem(key) !== lastRead)
    throw Error('Another tab changed this workspace. Export a ZIP before reloading.');
  if (raw !== lastRead) localStorage.setItem(key, raw);
  lastRead = raw;
}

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
