import { zipSync } from 'fflate';

// The workspace uses absolute virtual paths. Extraction should recreate the
// same tree directly under the directory the user chooses.
export function workspaceZip(files: ReadonlyMap<string, string>) {
  if (!files.size) throw Error('There are no workspace files to download.');
  const encoder = new TextEncoder();
  const entries: Record<string, Uint8Array> = Object.create(null);
  for (const [path, text] of files) {
    const name = path.slice(1);
    if (!path.startsWith('/') || /[\\:\0]/.test(name) ||
        name.split('/').some(part => !part || part === '.' || part === '..'))
      throw Error('Cannot archive this workspace path: ' + path);
    for (let i = path.indexOf('/', 1); i !== -1; i = path.indexOf('/', i + 1)) {
      if (files.has(path.slice(0, i))) throw Error(path.slice(1, i) + ' is both a file and a folder.');
    }
    entries[name] = encoder.encode(text);
  }
  return zipSync(entries, { level: 6 });
}
