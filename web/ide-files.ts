import { readSetting } from './program-storage.js';

export const isAsm = (p: string) => /\.(asm|emberasm|s)$/i.test(p);
export const supported = (p: string) => isAsm(p) || /\.(ember|mbr)$/i.test(p);
export const storageKey = 'ember.ide.project.v1';
export type Project = {
  entry?: string;
  files: [string, string][];
  active: string;
  tabs: string[];
  breakpoints: [string, number[]][];
};
export function browserProject(storage: Pick<Storage, 'getItem' | 'setItem'>): Project {
  const raw = storage.getItem(storageKey);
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
      !project.files.length ||
      !project.files.every((p) => Array.isArray(p) && typeof p[0] === 'string' && typeof p[1] === 'string')
    )
      throw Error('Invalid saved workspace');
    return project;
  }
  // Seed once from the playground. Both editors then keep independent drafts.
  const files = new Map<string, string>();
  const main = readSetting(storage, 'source');
  files.set(
    '/main.mbr',
    main ??
      `// Compute a factorial and light the lamp on success.
io success: Lamp
io display: TextOut = textOut(16)

fn factorial(n: Uint): Uint {
  if n <= 1 {
    1
  } else {
    n * factorial(n - 1)
  }
}

fn main() {
  let result = factorial(5)
  *(1000 as *Uint) = result
  *success = result == 120

  let message = "Hello, Ember!"
  let i = 0
  while i < message.size {
    display[i] = message[i]
    i = i + 1
  }
}
`,
  );
  for (const [path, text] of JSON.parse(readSetting(storage, 'files') ?? '[]')) {
    if (typeof path === 'string' && path.startsWith('/') && !files.has(path) && typeof text === 'string')
      files.set(path, text);
  }
  let asm = '/sum.asm';
  while (files.has(asm)) asm = '/demo' + asm;
  files.set(
    asm,
    readSetting(storage, 'program.draft') ??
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
  return { files: [...files], active: '/main.mbr', tabs: ['/main.mbr', asm], breakpoints: [] };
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
      else if (supported(path)) {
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
export async function saveLocal(
  root: FileSystemDirectoryHandle,
  path: string,
  expected: string | undefined,
  text: string,
) {
  const parts = path.slice(1).split('/');
  if (
    !path.startsWith('/') ||
    !supported(path) ||
    parts.some((p) => !p || p.startsWith('.') || /[\\\0]/.test(p))
  )
    throw Error('Invalid local source path.');
  const name = parts.pop()!;
  let dir = root;
  for (const part of parts) dir = await dir.getDirectoryHandle(part, { create: expected === undefined });
  let handle: FileSystemFileHandle;
  try {
    handle = await dir.getFileHandle(name);
    if (expected === undefined || (await readText(await handle.getFile())) !== expected)
      throw Error('File changed on disk. Download your edit before reopening the folder.');
  } catch (e) {
    if (!(e instanceof DOMException && e.name === 'NotFoundError' && expected === undefined)) throw e;
    handle = await dir.getFileHandle(name, { create: true });
  }
  const stream = await handle.createWritable();
  try {
    await stream.write(text);
    await stream.close();
  } catch (e) {
    await stream.abort().catch(() => {});
    throw e;
  }
}
