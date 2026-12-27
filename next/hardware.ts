import { validated, type Workspace } from './storage.js';

type Apply = (updated: Workspace, reveal?: string, run?: boolean) => void;
type Hardware = typeof import('../web/hardware.js');
let dispose: (() => void) | undefined;

export function closeHardware() {
  dispose?.();
  dispose = undefined;
}

function element<T extends keyof HTMLElementTagNameMap>(tag: T, text = '', cls = '') {
  const el = document.createElement(tag);
  el.textContent = text;
  el.className = cls;
  return el;
}
const icon = (id: string) => element('i', '', 'codicon codicon-' + id);

function editText(area: HTMLElement, changed: () => void) {
  const input = element('textarea');
  input.setAttribute('aria-label', 'board.toml source');
  input.setAttribute('autocorrect', 'off');
  input.autocapitalize = 'none';
  input.spellcheck = false;
  input.oninput = changed;
  area.append(input);
  let crlf = false;
  return {
    read: () => crlf ? input.value.replaceAll('\n', '\r\n') : input.value,
    write(text: string) {
      crlf = text.includes('\r\n');
      input.value = text;
    },
    dispose: () => input.remove(),
  };
}

// Device templates and the visual board editor load only when this pane opens.
// Work on a detached copy until the board and every generated file are ready.
export async function openHardware(state: Workspace, apply: Apply, error: (text: string) => void) {
  if (dispose) return;
  const previous = document.activeElement;
  const pane = element('div');
  pane.id = 'board-workspace';
  pane.setAttribute('role', 'region');
  pane.setAttribute('aria-label', 'Hardware');
  const tree = element('div', '', 'board-tree');
  const count = element('small');
  const title = element('div', 'Hardware', 'board-heading');
  title.append(count);
  const outline = element('div');
  outline.id = 'board-outline';
  tree.append(title, outline);
  const strip = element('div', '', 'board-strip');
  const tab = element('div', 'board.toml', 'board-tab');
  tab.prepend(icon('circuit-board'));
  const back = element('button', 'Back to editor');
  back.title = 'Back to editor (Esc)';
  back.prepend(icon('arrow-left'));
  strip.append(tab, back);
  const area = element('div', 'Loading hardware…');
  area.id = 'board-editor';
  pane.append(tree, strip, area);
  document.body.append(pane);
  back.focus({preventScroll:true});

  let dirty = false;
  let editor: ReturnType<Hardware['hardware']> | undefined;
  const discard = () => !dirty || confirm('Discard unsaved changes to board.toml?');
  back.onclick = () => { if (discard()) closeHardware(); };
  pane.onkeydown = event => {
    if (event.isComposing) return;
    if (event.key === 'Escape') back.click();
    else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') editor?.save();
    else return;
    event.preventDefault();
    event.stopPropagation();
  };
  function warn(event: BeforeUnloadEvent) {
    if (dirty) { event.preventDefault(); event.returnValue = true; }
  }
  window.addEventListener('beforeunload', warn);
  dispose = () => {
    window.removeEventListener('beforeunload', warn);
    editor?.dispose();
    pane.remove();
    if (previous instanceof HTMLElement && previous.isConnected) previous.focus({preventScroll:true});
  };
  function fail(reason: unknown) {
    if (!pane.isConnected) return;
    closeHardware();
    error(reason instanceof Error ? reason.message : String(reason));
  }

  try {
    const url = new URL('../hardware.js', import.meta.url);
    url.search = new URL(import.meta.url).search;
    const { hardware, activateBoard, parseBoard, boardText, expandDevices }: Hardware = await import(url.href);
    if (!pane.isConnected) return;
    const draft = validated(state);
    const files = draft.files;
    let text = files['board.toml'] ?? files['board.json'];
    activateBoard();
    if (text !== undefined) {
      try {
        const board = parseBoard(text);
        activateBoard(board);
        if (files['board.toml'] === undefined) text = boardText(board);
      } catch { /* Malformed configuration opens in Source for repair. */ }
    }
    const paths = () => Object.keys(files).filter(p => /\.ts$/i.test(p)).map(p => '/' + p);
    // The board format uses a leading slash. The shared editor always stores
    // relative paths, including the entry file and current selection.
    const relative = (path: string) => path.replace(/^\//, '');
    function addProgram(file: string, code: string) {
      const used = new Set([...Object.keys(files), ...draft.dirs].map(p => p.toLowerCase()));
      const base = relative(file);
      let path = base;
      for (let n = 1; used.has(path.toLowerCase()); n++)
        path = base.replace(/(\.[^.]+)$/, '-' + n + '$1');
      files[path] = code;
      draft.entry = path;
      return path;
    }
    function publish(reveal?: string, run = false) {
      if (!pane.isConnected) return;
      try {
        if (reveal) draft.active = reveal;
        apply(validated(draft), reveal, run);
        closeHardware();
      } catch (e) { fail(e); }
    }
    let reveal: string | undefined;
    const trigger = element('button');
    area.replaceChildren();
    editor = hardware(trigger, (demo, file) => {
      if (demo && file) reveal = addProgram(file, demo);
      // Save & open TypeScript calls source() immediately after this callback.
      // Give that action priority, then deliver a single workspace update.
      queueMicrotask(() => publish(reveal, !!demo));
    }, paths, (path, _code, program) => {
      addProgram('counter.mbr', program);
      reveal = relative(path);
    }, path => files[relative(path)], {
      area, outline, editText,
      text: () => text,
      local: () => true,
      show: () => {},
      changed(modified, devices) {
        dirty = modified;
        tab.classList.toggle('modified', modified);
        count.textContent = devices + (devices === 1 ? ' device' : ' devices');
      },
      source(path) {
        if (discard()) publish(relative(path));
      },
      row(id, name, action, extra) {
        const row = element('button');
        row.title = name;
        row.append(icon(id), element('span', name));
        if (extra) row.append(element('small', extra));
        row.onclick = action;
        return row;
      },
      directory(name) {
        const label = element('div', name, 'board-group');
        label.prepend(icon('folder-opened'));
        return label;
      },
      async save(board, _demo, generated, raw) {
        const created = expandDevices(board, [...paths(), ...draft.dirs.map(p => '/' + p)]);
        if (generated) created.set(generated.path, generated.text);
        const next = { ...files };
        for (const [path, source] of created) {
          if (Object.hasOwn(next, relative(path))) throw Error('File already exists: ' + path);
          next[relative(path)] = source;
        }
        next['board.toml'] = created.size ? boardText(board) : raw ?? boardText(board);
        validated({ ...draft, files: next });
        Object.assign(files, next);
        text = files['board.toml'];
        activateBoard(board);
      },
    });
    trigger.click();
  } catch (e) { fail(e); }
}
