import type { StdLibrary } from './ide-stdlib.js';
import { registerToml } from './ide-toml.js';
import { workspaceZip } from './ide-zip.js';
import { collaboration, type SharedProject } from './collab.js';
import { nativeEditor, textChange } from './ide-text.js';
import { createChat } from './ide-chat.js';
import type * as M from 'monaco-editor';
import { definition, registerLanguages, projectSymbols, type Model, type SymbolInfo } from './ide-language.js';
import {
  browserProject,
  projectBoard,
  checkLocal,
  primaryEntry,
  memberEntries,
  workspaceTemplate,
  availablePath,
  playgroundFiles,
  projectKey,
  localWorkspaces,
  defaultWorkspace,
  createFork,
  isAsm,
  isConfig,
  manifestTemplate,
  configPaths,
  readLock,
  writeLock,
  picker,
  readFolder,
  saveLocal,
  readText,
  supported,
  type Project,
} from './ide-files.js';
import type { TestLocation, TestReport } from './test-worker.js';
import { compile, projectInput, projectPath, workspaceManifest, workspaceMembers, sourceSpan, validPath, ENTRY, type Build } from './compiler.js';
import { assemble, type Program, type LineAddresses } from './assembler.js';
import { cpuExports, STACK_BOTTOM } from './cpu.js';
import { valueView } from './value.js';
import { instance } from './toolchain.js';
import { stepDestination, formatWord, lookupAddress, type StepMode } from './debugger.js';
import { Libraries, libraryName } from './github.js';
import { activateBoard, board, boardPath, boardText, legacyBoardPath, parseBoard, type Board } from './board.js';
import { expandDevices } from './device-files.js';
import {hardware} from './hardware.js';
import { loadImage, instructionStatus } from './runtime.js';
import { frameInspector } from './ide-frames.js';
import type { Tree } from './language.js';

const $ = (id: string) => document.getElementById(id)!;
const btn = (id: string) => $(id) as HTMLButtonElement;
const input = (id: string) => $(id) as HTMLInputElement;
const dialog = (id: string) => $(id) as HTMLDialogElement;
import { BoardSession } from './board-session.js';
const localCpu = cpuExports(instance);
let cpu = localCpu;
let simulation: BoardSession | undefined;
const isPeripheral = (p:string) => /\.ts$/i.test(p);
function element<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', text = '') {
  const el = document.createElement(tag);
  el.className = cls;
  el.textContent = text;
  return el;
}
function icon(id: string) {
  const el = element('i', 'codicon codicon-' + id);
  el.setAttribute('aria-hidden', 'true');
  return el;
}
for (const el of document.querySelectorAll<HTMLElement>('[data-icon]')) {
  el.prepend(icon(el.dataset.icon!));
  if (el.title) el.setAttribute('aria-label', el.title);
}
function directory(name: string) {
  const label = element('div', 'dir', name);
  label.prepend(icon('folder-opened'));
  return label;
}
function row(id: string, text: string, action: () => void, extra = '') {
  const b = element('button', 'item');
  b.append(icon(id), element('span', '', text));
  if (extra) b.append(element('small', '', extra));
  b.title = text;
  b.onclick = action;
  return b;
}
let noticeTimer = 0;
function notify(msg: string) {
  $('notice').hidden = false;
  $('notice').textContent = msg;
  clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => ($('notice').hidden = true), 5500);
}
function error(e: unknown) {
  if (e instanceof DOMException && e.name === 'AbortError') return;
  notify(e instanceof Error ? e.message : String(e));
}
function on(id: string, action: () => unknown) {
  $(id).onclick = async () => {
    try {
      await action();
    } catch (e) {
      error(e);
    }
  };
}
const amd = (
  window as unknown as {
    require: {
      config(opts: unknown): void;
      (deps: string[], done: () => void, fail: (e: unknown) => void): void;
    };
  }
).require;
amd.config({ paths: { vs: new URL('vs', document.baseURI).href } });
const m = await new Promise<typeof M>((resolve, reject) =>
  amd(['vs/editor/editor.main'], () => resolve((window as unknown as { monaco: typeof M }).monaco), reject),
).catch((e) => {
  $('loading').textContent = 'Monaco failed to load. Reload the page to retry.';
  throw e;
});
m.languages.register({id:'peripheral-ts'});
m.languages.setMonarchTokensProvider('peripheral-ts',{tokenizer:{root:[
  [/\/\/.*/, 'comment'], [/'[^']*'|"[^"]*"/,'string'], [/\b(?:const|let|function|export|import|default|return|if|else|from|type|interface|new)\b/,'keyword'],
  [/\b(?:definePeripheral|clock|irqLine|ramPort|rw32|ro32|wo32|w1c32)\b/,'type'],[/\b(?:0x[0-9a-fA-F]+|\d+)\b/,'number']
]}});
const generated = ':generated';
const files = new Map<string, Model>(),
  views = new Map<string, M.editor.ICodeEditorViewState>();
const originals = new Map<string, string>();
const dirty = new Set<string>();
const nameOf = (p: string) => (p === generated ? 'Generated.asm' : p.split('/').pop()!);
const display = (p: string) =>
  p === generated ? 'Generated.asm' : p.startsWith('/') ? p.slice(1) : libraryName(p);
const asmFile = (p: string) => p === generated || isAsm(p);
const writable = (p: string) => p.startsWith('/');
const hasProjectFiles = () => [...files.keys()].some(writable);
const pathOf = (model: Model) => [...files].find(([, v]) => v === model)?.[0]!;
const content = (model: Model) => model.getValue(m.editor.EndOfLinePreference.TextDefined, true);
const invite = /^#share=([0-9a-f]{64})$/.exec(location.hash)?.[1] ?? '';
const guest = !!invite;
let localId = /^#local=([0-9a-f]{32})$/.exec(location.hash)?.[1] ?? '';
let localName = defaultWorkspace;
let sharing = guest, boardConflict = false;
let renaming: [string,string] | undefined;
let folder: FileSystemDirectoryHandle | undefined;
let boardFile: string | undefined;
let legacyDiskBoard = false;
let savingBoard = false;
let addressMode = false;
let boardOpen = false, boardSelected = false, boardDirty = false;
const deviceCount = () => (board?.parts.length ?? 0) + (board?.nodes?.length ?? 0);
let boardCount = deviceCount();
let active = '',
  entry = '',
  tabs: string[] = [],
  library = new Libraries(),
  index: SymbolInfo[] = [];
let pending = 0,
  updating = false,
  storeFailed = false,
  storageBlocked = false;
const bp = new Map<string, number[]>();
const narrow = matchMedia('(max-width:700px)'),
  compact = matchMedia('(max-width:920px)');
registerToml(m, () => files.keys());
registerLanguages(
  m,
  () => index,
  (model, line, col) => show(pathOf(model), line, col),
);
$('editor').replaceChildren();
await document.fonts.load('14px EmberMono').catch(() => {});
const editor = m.editor.create($('editor'), {
  model: null,
  theme: 'ember-coal',
  automaticLayout: true,
  glyphMargin: true,
  minimap: { enabled: false },
  fontFamily: 'EmberMono, Consolas, "Liberation Mono", monospace',
  fontSize: narrow.matches ? 13 : 14,
  lineHeight: narrow.matches ? 21 : 24,
  lineNumbersMinChars: 3,
  padding: { top: 12, bottom: 12 },
  scrollBeyondLastLine: false,
  stickyScroll: { enabled: false },
  overviewRulerBorder: false,
  tabSize: 2,
  insertSpaces: true,
  detectIndentation: false,
  renderLineHighlight: 'all',
  occurrencesHighlight: 'off',
  fixedOverflowWidgets: true,
  bracketPairColorization: { enabled: true },
  smoothScrolling: true,
  ariaLabel: 'Ember IDE editor',
  wordBasedSuggestions: 'currentDocument',
});
const execution = editor.createDecorationsCollection();
const bpIds = new Map<string, string[]>();
function modelFor(path: string, text: string) {
  const uri = m.Uri.from({
    scheme: 'ember',
    path: writable(path) ? path : '/.virtual/' + encodeURIComponent(path),
  });
  const language = isConfig(path) ? 'ember-toml' : isPeripheral(path) ? 'peripheral-ts'
    : asmFile(path) ? 'emberasm' : 'ember';
  const model = m.editor.createModel(text, language, uri);
  model.updateOptions({ tabSize: 2, insertSpaces: true });
  files.set(path, model);
  if (writable(path))
    model.onDidChangeContent(e => {
      if (updating) return;
      if (sharing) room.edit(path,e,model);
      if (folder) {
        if (content(model) !== originals.get(path)) dirty.add(path);
        else dirty.delete(path);
      }
      // Monaco tracks the line numbers of gutter decorations as text moves.
      const lines = (bpIds.get(path) ?? []).flatMap(
        (id) => model.getDecorationRange(id)?.startLineNumber ?? [],
      );
      if (lines.length || bp.has(path)) bp.set(path, [...new Set(lines)]);
      invalidate();
      persist();
      drawFiles();
      schedule();
    });
  paintPoints(path);
  return model;
}
function workspaceFiles(): [string, string][] {
  return [...files].filter(([p]) => writable(p)).map(([p, v]) => [p, content(v)]);
}
function projectSnapshot(sources: [string, string][]): Project {
  return {
    version: 2,
    entry,
    files: sources,
    active: writable(active) ? active : entry,
    tabs: tabs.filter(writable),
    breakpoints: [...bp].filter(([p]) => writable(p)),
  };
}
function saveBrowserProject(project: Project) {
  if (localId) project.name = localName;
  localStorage.setItem(projectKey(localId), JSON.stringify(project));
}
function writeBrowserWorkspace(hardware: string | undefined, generated?: Map<string,string>) {
  if (guest) return;
  if (storageBlocked) throw Error('Browser storage unavailable. Download edits to keep them.');
  const project = projectSnapshot(workspaceFiles());
  if (generated) project.files.push(...generated);
  if (hardware !== undefined) project.files.push([boardPath, hardware]);
  saveBrowserProject(project);
}

function persist() {
  if (updating) return;
  if (sharing) {
    room.sync(renaming);
    renaming = undefined;
  }
  if (guest) {
    $('saved').textContent = 'Shared workspace';
    return;
  }
  if (folder) {
    $('saved').textContent = dirty.size ? dirty.size + ' unsaved' : 'Local folder';
    $('saved').classList.toggle('bad', dirty.size > 0);
    return;
  }
  try {
    writeBrowserWorkspace(boardFile);
    storeFailed = false;
  } catch (e) {
    if (!storeFailed) error(e);
    storeFailed = true;
  }
  $('saved').textContent = storeFailed ? 'Not saved' : 'Saved in browser';
  $('saved').classList.toggle('bad', storeFailed);
}
function unsaved() {
  return !!dirty.size || storeFailed || boardDirty || savingBoard;
}
window.addEventListener('beforeunload', (event) => {
  if (unsaved()) {
    event.preventDefault();
    event.returnValue = true;
  }
});
let split = false,
  syncing = false,
  side: M.editor.IStandaloneCodeEditor | undefined;
let asmMarks: M.editor.IEditorDecorationsCollection | undefined;
const sourceMarks = editor.createDecorationsCollection();
let reverse = new Map<string, number[]>();
function highlighted(lines: number[]) {
  return [...new Set(lines)].map((line) => ({
    range: new m.Range(line, 1, line, 1),
    options: { isWholeLine: true, className: 'line-pair' },
  }));
}
function updateSelection() {
  const sel = editor.getSelection();
  if (!sel || syncing || $('assembly').hidden || !side) return;
  sourceMarks.clear();
  const matches: number[] = [];
  for (let n = sel.startLineNumber; n <= sel.endLineNumber && n < sel.startLineNumber + 5000; n++)
    matches.push(...(reverse.get(active + ':' + n) ?? []));
  asmMarks?.set(highlighted(matches));
  if (matches.length) side.revealLineInCenterIfOutsideViewport(matches[0]);
  $('mapping').textContent = matches.length ? matches.length + ' mapped lines' : '';
}
function fromAsm(sel: M.Selection) {
  if (syncing || $('assembly').hidden || !side) return;
  const build = (session ?? image)?.build;
  if (!build) return;
  asmMarks?.clear();
  sourceMarks.clear();
  let path = '';
  const rows: number[] = [];
  for (let n = sel.startLineNumber; n <= sel.endLineNumber && n <= build.lines.length; n++) {
    const loc = build.lines[n - 1];
    if (!loc) continue;
    const span = sourceSpan(build, loc);
    const p = mapFile(span.file);
    if (!files.has(p)) continue;
    path ||= p;
    if (p === path) rows.push(span.line);
  }
  if (!path) {
    $('mapping').textContent = 'No source';
    return;
  }
  syncing = true;
  try {
    if (active !== path) show(path);
    sourceMarks.set(highlighted(rows));
    editor.revealLineInCenterIfOutsideViewport(rows[0]);
    $('mapping').textContent = nameOf(path) + ' · ' + rows[0];
  } finally {
    syncing = false;
  }
}
function liveAsm() {
  const enabled = split && !!active && !asmFile(active);
  $('assembly').hidden = !enabled;
  $('split').hidden = asmFile(active);
  $('split').setAttribute('aria-pressed', String(enabled));
  sourceMarks.clear();
  asmMarks?.clear();
  if (!enabled) {
    side?.setModel(null);
    return;
  }
  if (!side) {
    side = m.editor.create($('asm-editor'), {
      model: null,
      theme: 'ember-coal',
      automaticLayout: true,
      readOnly: true,
      ariaLabel: 'Live EmberASM',
      fontFamily: 'EmberMono, monospace',
      fontSize: 13,
      lineHeight: 21,
      lineNumbersMinChars: 3,
      minimap: { enabled: false },
      scrollBeyondLastLine: false,
      stickyScroll: { enabled: false },
      occurrencesHighlight: 'off',
      wordWrap: 'on',
      glyphMargin: true,
    });
    asmMarks = side.createDecorationsCollection();
    side.onDidChangeCursorSelection((e) => fromAsm(e.selection));
    side.onMouseDown((e) => {
      if (e.target.type === m.editor.MouseTargetType.GUTTER_GLYPH_MARGIN && e.target.position)
        toggle(generated, e.target.position.lineNumber);
    });
    chat.register(side);
  }
  const build = (session ?? image)?.build;
  reverse.clear();
  if (!build?.assembly) {
    side.setModel(null);
    $('mapping').textContent = image ? 'No assembly' : 'Check Problems';
    return;
  }
  syncing = true;
  try {
    const model = files.get(generated) ?? modelFor(generated, build.assembly);
    if (side.getModel() !== model) side.setModel(model);
    build.lines.forEach((loc, i) => {
      if (!loc) return;
      const at = sourceSpan(build, loc),
        key = mapFile(at.file) + ':' + at.line;
      let arr = reverse.get(key);
      if (!arr) reverse.set(key, (arr = []));
      arr.push(i + 1);
    });
  } finally {
    syncing = false;
  }
  updateSelection();
}
on('split', () => {
  split = !split;
  if (split && !image && !session) check();
  if (split && compact.matches) $('dock').hidden = true;
  liveAsm();
  updateToggles();
});
on('close-asm', () => btn('split').click());
on('ask-asm', () => {
  if (side?.getModel()) chat.open(side);
});
editor.onDidChangeCursorSelection(updateSelection);

let restoreInspector = false;
function closeChat() {
  if ($('chat').hidden) return;
  $('chat').hidden = true;
  if (restoreInspector && !compact.matches) $('inspector').hidden = false;
  $('ask').classList.remove('selected');
}
const chat = createChat(m, {
  files: () => [...files].map(([p, model]) => ({ path: p, model, editable: writable(p) })),
  tabs: () => tabs,
  applyEdit({ path, original, start, end, after }, signal) {
    signal.throwIfAborted();
    let model = files.get(path);
    if (original === null) {
      if (model || !writable(path) || !validPath(path) || !supported(path))
        throw Error('Choose an unused workspace source path.');
      model = modelFor(path, '');
      if (!entry || path === workspaceManifest || /^\/main\.(mbr|ember)$/.test(path)) entry = primary();
    } else if (!model || !writable(path) || model.getValue() !== original) {
      throw Error('File changed. Ask again against the current version.');
    }
    const range = m.Range.fromPositions(model.getPositionAt(start), model.getPositionAt(end));
    model.pushStackElement();
    model.pushEditOperations([], [{ range, text: after }], () => null);
    model.pushStackElement();
    if (!active) show(path);
  },
  entry: () => entry,
  editor: () => (side?.hasTextFocus() ? side : editor),
  diagnostics: () => [...$('problems').children].map((x) => x.textContent).join('\n'),
  reveal: (file) => {
    closeChat();
    show(file.path);
  },
  open: () => {
    endEditing();
    endMenu();
    closeDrawers();
    if ($('chat').hidden) restoreInspector = !$('inspector').hidden;
    $('inspector').hidden = true;
    $('chat').hidden = false;
    $('ask').classList.add('selected');
  },
  close: closeChat,
});
chat.register(editor);

function members() {
  return workspaceMembers(files.get(workspaceManifest)?.getValue());
}
function primary() {
  return primaryEntry(files.keys(), members());
}
const boardSection = $('board-section') as HTMLDetailsElement;
function openBoard() {
  endEditing();
  endMenu();
  closeDrawers();
  if (compact.matches) {
    closeChat();
    $('dock').hidden = true;
  }
  boardOpen = boardSelected = true;
  boardSection.open = true;
  drawFiles();
  updateToggles();
}
function closeBoard() {
  if (savingBoard) return notify('Saving board.toml…');
  if (boardDirty && !confirm('Discard unapplied hardware changes?')) return;
  resetBoardTab();
  endMenu();
  drawFiles();
}
function resetBoardTab() {
  boardConflict = false;
  hardwareTab.dispose();
  boardOpen = boardSelected = boardDirty = false;
  boardCount = deviceCount();
}
function show(path: string, line?: number, col = 1) {
  if (path === boardPath) return btn('hardware').click();
  const model = files.get(path);
  if (!model) return;
  if (boardSelected) {
    boardSelected = false;
    endMenu();
    drawFiles();
  }
  if (active !== path) {
    if (active && editor.getModel()) views.set(active, editor.saveViewState()!);
    if (!updating && (isAsm(path) || isAsm(active)) && session?.path !== path) invalidate();
    const needsBuild = path === generated && !image?.build?.assembly;
    if (needsBuild && active !== generated) {
      // When returning from a standalone assembly tab, compile the Ember
      // entry again instead of showing a stale read-only listing.
      const result = check(false, entry);
      if (!result?.build?.assembly) {
        drawFiles();
        pane('problems');
        return;
      }
    }
    active = path;
    if (!tabs.includes(path)) tabs.push(path);
    editor.setModel(model);
    editor.updateOptions({ readOnly: !writable(path) });
    $('touchbar').classList.toggle('readonly', !writable(path));
    if (views.has(path)) editor.restoreViewState(views.get(path)!);
    drawFiles();
    persist();
    paintPc();
    updateNumbers();
    if (!syncing) liveAsm();
    chat.summary();
    if (!syncing && !session && !updating && path !== generated) schedule();
  }
  if (line) {
    editor.setPosition({ lineNumber: line, column: col });
    editor.revealLineInCenterIfOutsideViewport(line);
  }
  closeDrawers();
  if (!compact.matches && !syncing && $('chat').hidden) editor.focus();
}
function closeTab(path: string) {
  if (tabs.length === 1 && hasProjectFiles()) return;
  const at = tabs.indexOf(path);
  tabs = tabs.filter((p) => p !== path);
  if (!tabs.length) {
    // Closing the last library tab returns to the empty workspace.
    endMenu();
    active = '';
    editor.setModel(null);
    $('cursor').textContent = '';
    liveAsm();
  } else if (active === path) {
    const stay = boardSelected;
    show(tabs[Math.max(at - 1, 0)]);
    if (stay) openBoard();
  }
  drawFiles();
  persist();
}
function discard(path: string) {
  files.get(path)?.dispose();
  files.delete(path);
  views.delete(path);
  bpIds.delete(path);
  tabs = tabs.filter((p) => p !== path);
  bp.delete(path);
  dirty.delete(path);
}
let stdlib: StdLibrary | undefined;
const stdIndex = new Map<Model, SymbolInfo[]>();
function installStdlib() {
  if (!stdlib) return;
  for (const file of stdlib.files) {
    const path = 'ember-std@' + stdlib.revision.slice(0, 8) + '/' + file.path;
    const model = modelFor(path, file.source);
    stdIndex.set(model, file.symbols.map(s => ({ ...s, model, path })));
  }
}
function workspace(project: Project, dir?: FileSystemDirectoryHandle) {
  if (savingBoard) throw Error('Wait for board.toml to finish saving.');
  // Invalid board documents open in Source with no active hardware.
  const config = projectBoard(project, dir || guest || storageBlocked ? undefined : localStorage);
  invalidate();
  const created = config.board ? expandDevices(config.board, project.files.map(([path]) => path)) : new Map<string,string>();
  activateBoard(config.board);
  boardFile = created.size ? boardText(config.board!) : config.text;
  resetBoardTab();
  endEditing();
  endMenu();
  chat.reset();
  split = false;
  side?.setModel(null);
  $('output').replaceChildren();
  $('points').replaceChildren();
  $('cursor').textContent = '';
  input('value-expr').value = '';
  ($('dependencies') as HTMLDetailsElement).open = false;
  updating = true;
  editor.setModel(null);
  for (const path of [...files.keys()]) discard(path);
  originals.clear();
  dirty.clear();
  const diskBoard = project.files.find(([path]) => path === boardPath);
  if (dir && diskBoard) originals.set(boardPath, diskBoard[1]);
  legacyDiskBoard = !!dir && !diskBoard && boardFile !== undefined;
  bp.clear();
  stdIndex.clear();
  library = new Libraries();
  libraryConfig = undefined;
  folder = dir;
  active = '';
  index = [];
  for (const [path, lines] of project.breakpoints) bp.set(path, lines);
  for (const [path, text] of project.files) {
    if (path === boardPath || path === legacyBoardPath || !writable(path) || files.has(path)) continue;
    modelFor(path, text);
    if (dir) originals.set(path, text);
  }
  for (const [path, text] of created) {
    modelFor(path, text);
    if (dir) dirty.add(path);
  }
  if (dir && created.size) dirty.add(boardPath);
  // Pick the first user file before installing virtual library models.
  const first = files.keys().next().value;
  entry =
    project.entry && files.has(project.entry) ? project.entry : primary();
  installStdlib();
  tabs = project.tabs.filter((p) => files.has(p));
  $('project').textContent = guest ? 'Shared workspace' : dir?.name ?? localName;
  btn('local-workspaces').title = guest ? 'Shared workspace options' : 'Switch local workspace';
  $('browser').hidden = !dir;
  $('recover').hidden = guest || !!dir || storageBlocked || !playgroundFiles(localStorage).files.size;
  $('rename').hidden = $('delete').hidden = !!dir;
  if (boardFile !== undefined && !board) {
    if (first) show(entry || first);
    show(boardPath);
  } else if (boardFile !== undefined && !entry && ![...files.keys()].some(p => writable(p) && isAsm(p)) && !project.active) show(boardPath);
  else if (first) show(files.has(project.active) && writable(project.active) ? project.active : entry || first);
  else {
    closeDrawers();
    drawFiles();
  }
  updating = false;
  persist();
  check();
}
function restore() {
  let project: Project;
  try {
    project = browserProject(localStorage, localId);
    localName = localId && project.name ? project.name : defaultWorkspace;
    storageBlocked = false;
  } catch (e) {
    storageBlocked = true;
    if (localId) {
      localName = 'Unavailable fork';
      workspace({version:2, files:[], tabs:[], breakpoints:[], active:''});
      error(e);
      return;
    }
    project = browserProject({ getItem: () => null, setItem: () => {} });
  }
  try {
    workspace(project);
  } catch (e) {
    // Preserve an unreadable snapshot until the user takes explicit action.
    if (!folder) {
      storageBlocked = true;
      workspace({ files: [], tabs: [], breakpoints: [], active: '' });
    }
    error(e);
  }
}
function drawFiles() {
  if (sharing && !updating) room.changed();
  $('center').classList.toggle('board-view', boardSelected);
  $('board-editor').hidden = !boardSelected;
  $('outline').parentElement!.hidden = boardSelected;
  if (!boardSelected) boardSection.open = false;
  $('hardware').classList.toggle('selected', boardSelected);
  boardSection.hidden = boardFile === undefined && !boardOpen;
  const modifiedBoard = boardDirty || dirty.has(boardPath);
  $('board-summary').textContent = modifiedBoard
    ? 'Modified'
    : boardFile !== undefined && !board ? 'Invalid TOML'
    : boardCount + (boardCount === 1 ? ' device' : ' devices');
  $('empty-workspace').hidden = !!active || boardSelected;
  $('editor').hidden = !active;
  $('file-title').textContent = boardSelected ? 'Hardware' : active ? nameOf(active) + (dirty.has(active) ? ' •' : '') : 'Workspace';
  const tree = $('files'),
    bar = $('tabs');
  const dependencies = $('dependency-files');
  const scroll = tree.scrollTop, dependencyScroll = dependencies.scrollTop;
  const empty = !hasProjectFiles();
  tree.replaceChildren();
  dependencies.replaceChildren();
  bar.replaceChildren();
  const fileIcon = (p: string) => {
    const i = icon(isConfig(p) ? 'settings-gear' : asmFile(p) ? 'circuit-board' : 'flame');
    i.classList.add(isConfig(p) || asmFile(p) ? 'asm' : 'ember');
    return i;
  };
  for (const p of tabs) {
    const tab = element('div', 'tab' + (!boardSelected && p === active ? ' active' : ''));
    const item = element('button', '', (dirty.has(p) ? '● ' : '') + nameOf(p));
    item.title = display(p);
    item.onclick = () => show(p);
    item.prepend(fileIcon(p));
    const close = element('button', 'close');
    close.title = 'Close ' + nameOf(p);
    close.append(icon('close'));
    close.onclick = () => closeTab(p);
    close.hidden = tabs.length === 1 && !empty;
    tab.append(item, close);
    bar.append(tab);
    tab.onauxclick = (e) => {
      if (e.button === 1) closeTab(p);
    };
  }
  if (boardOpen) {
    const tab = element('div', 'tab' + (boardSelected ? ' active' : ''));
    const label = element('button', '', (modifiedBoard ? '● ' : '') + 'Hardware');
    label.prepend(icon('circuit-board'));
    label.onclick = () => btn('hardware').click();
    const close = element('button', 'close');
    close.title = 'Close Hardware';
    close.setAttribute('aria-label', close.title);
    close.append(icon('close'));
    close.onclick = closeBoard;
    tab.append(label, close);
    bar.append(tab);
  }
  bar.querySelector('.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  let dir = '';
  const paths = [...files.keys()];
  if (boardFile !== undefined) paths.push(boardPath);
  for (const p of paths
    .filter((p) => p !== generated)
    .sort(
      (a, b) =>
        Number(!writable(a)) - Number(!writable(b)) ||
        a.split('/').length - b.split('/').length ||
        a.localeCompare(b),
    )) {
    const list = writable(p) ? tree : dependencies;
    const parent = display(p).split('/').slice(0, -1).join('/');
    if (parent !== dir) {
      dir = parent;
      if (dir) list.append(directory(dir));
    }
    if (p === boardPath) {
      const item = row('circuit-board', legacyDiskBoard ? 'board.json' : 'board.toml', () => show(p), modifiedBoard ? '●' : '');
      item.title = legacyDiskBoard ? 'Open legacy board.json. Save as board.toml.' : 'Open board.toml in Hardware';
      item.classList.toggle('current', boardSelected);
      list.append(item);
      continue;
    }
    const item = row('file', nameOf(p), () => show(p), dirty.has(p) ? '●' : !writable(p) ? 'read only' : '');
    item.title = display(p);
    item.firstChild!.replaceWith(fileIcon(p));
    item.classList.toggle('current', !boardSelected && p === active);
    item.classList.toggle(
      'bad',
      m.editor.getModelMarkers({ resource: files.get(p)!.uri, owner: 'ember', take: 1 }).length > 0,
    );
    if (parent) item.classList.add('nested');
    list.append(item);
  }
  const manifest = configPaths(entry).manifest;
  dependencies.prepend(row('settings-gear', files.has(manifest) ? 'Open manifest' : 'Create ember.toml',
    () => files.has(manifest) ? show(manifest) : add(manifest, manifestTemplate)));
  if (files.has(workspaceManifest)) {
    dependencies.prepend(row('folder-opened', 'Workspace settings', () => show(workspaceManifest)));
    dependencies.prepend(row('list-selection', 'Select project', () => btn('target').click(), entry.split('/').at(-2)));
  } else if ([...files.keys()].some(p => /^\/.+\/(main|lib)\.(mbr|ember)$/.test(p))) {
    dependencies.prepend(row('new-file', 'Create ember.workspace.toml',
      () => add(workspaceManifest, workspaceTemplate(files.keys()))));
  }
  $('dependencies').hidden = false;
  if (!tree.childElementCount) tree.append(element('div', 'muted', 'No files'));
  tree.scrollTop = scroll;
  dependencies.scrollTop = dependencyScroll;
  for (const id of ['download', 'breakpoint', 'undo', 'redo', 'split', 'source-link', 'edit-definition'])
    btn(id).disabled = !active || boardSelected;
  btn('download-zip').disabled = empty && boardFile === undefined && !boardDirty;
  btn('save').disabled = btn('file-menu').disabled = !active && !boardSelected;
  btn('file-menu').setAttribute('aria-label', boardSelected
    ? (active ? 'Return to ' + nameOf(active) : 'Close Hardware')
    : 'File tabs and assembly tools');
  btn('save').title = boardSelected ? 'Save board.toml (Ctrl+S)' : 'Save file (Ctrl+S)';
  btn('save').setAttribute('aria-label', btn('save').title);
  for (const id of ['generated', 'refresh', 'target']) btn(id).disabled = empty;
  $('path').textContent =
    active ? display(active).replaceAll('/', '   ›   ') + (!writable(active) ? '   ·   Read only' : '') : '';
  $('language').textContent = boardSelected ? 'Hardware' : !active ? '' :
    isConfig(active) ? 'TOML' : isPeripheral(active) ? 'TypeScript' : asmFile(active) ? 'EmberASM' : 'Ember';
  $('cursor').hidden = boardSelected;
  $('copyasm').hidden = active !== generated;
  $('addresses').hidden = !asmFile(active);
  $('source-link').hidden = !active || isAsm(active);
  $('source-link').textContent = active === generated ? 'Go to source' : 'EmberASM';
  btn('rename').disabled = btn('delete').disabled = boardSelected || !writable(active);
  const multi = files.has(workspaceManifest);
  btn('target').title = multi ? 'Select project or entry file for Build, Run and Tests' : 'Choose Ember entry file';
  $('target').textContent = empty ? '' : (multi ? 'Project · ' : 'Entry · ') + display(isAsm(active) ? active : entry || active);
  document.title = boardSelected ? 'Hardware · Ember IDE' : active ? nameOf(active) + ' · Ember IDE' : 'Ember IDE';
  const outline = $('outline');
  outline.replaceChildren();
  for (const s of index.filter((s) => s.model === files.get(active) && s.kind !== 'let' && !s.declName))
    outline.append(
      row(
        s.kind === 'fn' ? 'symbol-method' : s.kind === 'label' ? 'symbol-key' : 'symbol-class',
        s.name,
        () => show(active, s.line, s.col),
        String(s.line),
      ),
    );
  if (!outline.childElementCount) outline.append(element('div', 'muted', 'No symbols'));
}
editor.onDidChangeCursorPosition(
  (e) => ($('cursor').textContent = 'Ln ' + e.position.lineNumber + ', Col ' + e.position.column),
);

function newPath(message: string, suggestion: string) {
  const raw = prompt(message, suggestion)?.trim();
  if (!raw) return;
  const path = raw.startsWith('/') ? raw : '/' + raw;
  if (!validPath(path) || (!supported(path) && path !== boardPath))
    throw Error('Use ember.workspace.toml, ember.toml, ember.lock or a .mbr, .ember, .ts, .asm, .emberasm or .s file');
  if (path === boardPath) {
    btn('hardware').click();
    return;
  }
  if (files.has(path)) throw Error('A file with that name already exists.');
  return path;
}
function add(path: string, text: string) {
  invalidate();
  modelFor(path, text);
  if (folder && originals.get(path) !== text) dirty.add(path);
  if (!entry || path === workspaceManifest || /^\/main\.(mbr|ember)$/.test(path)) entry = primary();
  show(path);
  check();
}
on('new', () => {
  const path = newPath('New file', hasProjectFiles() ? 'module.mbr' : 'main.mbr');
  if (path) add(path, path === workspaceManifest ? workspaceTemplate(files.keys()) : path.endsWith('/ember.toml') ? manifestTemplate :
    path.endsWith('/ember.lock') ? writeLock(new Map()) : '');
});
on('copyasm', () => {
  const path = newPath('Editable assembly copy', 'program.asm');
  if (!path) return;
  if (!isAsm(path)) throw Error('Use an assembly extension.');
  add(path, files.get(generated)!.getValue());
});
on('rename', () => {
  if (folder || !writable(active)) return;
  if (board?.nodes?.some(n => n.source === active))
    return notify('Remove this peripheral from Hardware and apply the change before renaming its file.');
  const path = newPath('Rename file. Update imports separately.', display(active));
  if (!path) return;
  const old = active,
    text = content(files.get(old)!);
  if (bp.has(old)) bp.set(path, bp.get(old)!);
  if (sharing) renaming = [old,path];
  discard(old);
  if (entry === old) entry = isAsm(path)||isPeripheral(path)||isConfig(path) ? primary() : path;
  add(path, text);
});
on('delete', () => {
  if (folder || !writable(active)) return;
  if (board?.nodes?.some(n => n.source === active))
    return notify('Remove this peripheral from Hardware and apply the change before deleting its file.');
  const last = ![...files.keys()].some(p => p !== active && writable(p));
  if (sharing && last && !boardFile && boardDirty) return notify('Apply your hardware draft first.');
  const warning = last && boardFile === undefined ? ' This is the last file. The workspace and chat will reset.' : '';
  if (!confirm(sharing ? 'Delete ' + display(active) + ' for everyone?' : 'Delete ' + display(active) + ' from browser storage?' + warning)) return;
  if (last) {
    if (boardFile === undefined) {
      if (sharing) return workspace({ version:2, files:[], active:'', tabs:[], breakpoints:[] });
      return startEmpty();
    }
    if (boardDirty && !confirm('Discard unapplied hardware changes?')) return;
    return workspace({ version: 2, files: [[boardPath, boardFile]], active: '', tabs: [], breakpoints: [] });
  }
  const old = active;
  invalidate();
  discard(old);
  if (entry === old) entry = primary();
  show(entry || [...files.keys()].find(writable)!);
  check();
});
function workspaceSnapshot() {
  if (savingBoard) throw Error('Wait for board.toml to finish saving.');
  const snapshot = new Map(workspaceFiles());
  if (boardDirty) hardwareTab.addDraft(snapshot);
  else if (boardFile !== undefined) snapshot.set(boardPath, boardFile);
  return snapshot;
}
on('download-zip', () => {
  const zip = workspaceZip(workspaceSnapshot());
  const link = element('a');
  link.href = URL.createObjectURL(new Blob([zip.slice()], { type: 'application/zip' }));
  link.download = (folder?.name ?? 'ember-workspace') + '.zip';
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
});
on('download', () => {
  const a = element('a');
  a.href = URL.createObjectURL(new Blob([content(files.get(active)!)], { type: 'text/plain' }));
  a.download = nameOf(active);
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 10000);
});
on('recover', () => {
  if (folder || sharing) return;
  const old = playgroundFiles(localStorage).files;
  choose('Copy a playground file into this workspace', (q) =>
    [...old].filter(([path]) => path.toLowerCase().includes(q)).map(([path, text]) => {
      const dest = availablePath(files, validPath(path) ? path : '/recovered.mbr');
      return { label: path, hint: 'Copy to ' + dest, run: () => add(dest, text) };
    }),
  );
});
on('import', () => input('upload').click());
input('upload').onchange = async () => {
  const selected = Array.from(input('upload').files ?? []);
  input('upload').value = '';
  try {
    const imported = await Promise.all(selected.map(async (f) => ['/' + f.name, await readText(f)] as const));
    if (savingBoard) throw Error('Wait for board.toml to finish saving.');
    for (const [path, text] of imported) {
      if (path === boardPath || path === legacyBoardPath) {
        if (boardFile !== undefined || boardDirty) {
          notify('Use Hardware → Board files → Import board to replace your current board.');
          continue;
        }
        const next = parseBoard(text);
        const sources = expandDevices(next, [...files.keys(), ...imported.map(([p]) => p)]);
        invalidate();
        for (const [file, code] of sources) {
          modelFor(file, code);
          if (folder) dirty.add(file);
        }
        activateBoard(next);
        boardFile = sources.size || path === legacyBoardPath ? boardText(next) : text;
        if (folder) dirty.add(boardPath);
        resetBoardTab();
        drawFiles();
        persist();
        check();
        continue;
      }
      if (!supported(path) || !validPath(path) || files.has(path)) {
        notify('Skipped ' + path + ' (existing or unsupported file)');
        continue;
      }
      add(path, text);
    }
  } catch (e) {
    error(e);
  }
};
on('local-workspaces', () => {
  if (sharing) return btn('share').click();
  const list = $('workspace-options');
  list.replaceChildren();
  for (const {id, name} of localWorkspaces(localStorage)) {
    const current = id === localId && !folder && !storageBlocked;
    const item = row(id ? 'repo-forked' : 'browser', name, () => {
      dialog('workspace-picker').close();
      if (saving || savingBoard) return notify('Wait for saving to finish.');
      if (!current) {
        if (!safeToLeave()) return;
        try {
          const next = browserProject(localStorage, id);
          if (id && !next.name) throw Error('This local fork is unavailable.');
          history.replaceState(null, '', location.pathname + location.search + (id ? '#local=' + id : ''));
          localId = id;
          restore();
        } catch (e) { error(e); }
      }
    }, current ? 'Current' : '');
    item.classList.toggle('current', current);
    list.append(item);
  }
  dialog('workspace-picker').showModal();
});
const safeToLeave = () => !unsaved() || confirm('Discard unsaved edits in this workspace?');
function startEmpty() {
  if (savingBoard) return notify('Saving board.toml…');
  if (boardDirty && !confirm('Discard unapplied hardware changes?')) return;
  const empty: Project = { version: 2, files: [], tabs: [], active: '', entry: '', breakpoints: [] };
  // Commit first. If storage is unavailable, keep the open workspace intact.
  saveBrowserProject(empty);
  storageBlocked = false;
  workspace(empty);
}
on('new-workspace', () => {
  const count = folder
    ? browserProject(localStorage, localId).files.length
    : [...files.keys()].filter(writable).length + Number(boardFile !== undefined);
  const warning = folder
    ? 'This closes the local folder' + (dirty.size ? ' and discards unsaved edits' : '') +
      '. Files on disk stay untouched.\n\n'
    : '';
  const message = 'Start an empty workspace? This clears ' + count + (count === 1 ? ' file' : ' files') +
    ' from ' + (localId ? '“' + localName + '”' : 'the browser workspace') + ' and resets its chat. This cannot be undone.';
  if (confirm(warning + message)) startEmpty();
});
for (const id of ['new', 'import', 'folder']) on('empty-' + id, () => btn(id).click());
$('empty-folder').hidden = $('folder').hidden = !picker();
on('folder', async () => {
  if (!safeToLeave()) return;
  const dir = await picker()!();
  const project = await readFolder(dir);
  workspace({ files: [...project], tabs: [], active: '', breakpoints: [] }, dir);
});
on('browser', () => {
  if (safeToLeave()) restore();
});
let saving = false;
on('save', async () => {
  if (boardSelected) return hardwareTab.save();
  if (!writable(active)) {
    btn('download').click();
    return;
  }
  if (!folder) {
    persist();
    if (!storeFailed) notify(guest ? 'Open Share to fork this workspace or download a ZIP.' : 'Saved in browser');
    return;
  }
  const path = active,
    model = files.get(path)!;
  if (saving || savingBoard || !dirty.has(path)) return;
  saving = true;
  try {
    const text = content(model);
    await saveLocal(folder, path, originals.get(path), text);
    if (files.get(path) === model) {
      originals.set(path, text);
      if (content(model) === text) dirty.delete(path);
      persist();
      drawFiles();
      notify('Saved ' + nameOf(path));
    }
  } finally {
    saving = false;
  }
});
type Choice = { label: string; hint?: string; run: () => void };
function choose(placeholder: string, list: (q: string) => Choice[]) {
  const pick = dialog('picker'),
    q = input('query'),
    results = $('results');
  q.value = '';
  q.placeholder = placeholder;
  q.setAttribute('aria-label', placeholder);
  let current = 0;
  function select(i: number) {
    const rows = results.querySelectorAll('button');
    if (!rows.length) return;
    current = (i + rows.length) % rows.length;
    rows.forEach((b, j) => b.classList.toggle('chosen', j === current));
    rows[current].scrollIntoView({ block: 'nearest' });
  }
  q.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      results.querySelectorAll('button')[current]?.click();
    }
    if (['ArrowDown', 'ArrowUp'].includes(e.key)) {
      e.preventDefault();
      select(current + (e.key === 'ArrowDown' ? 1 : -1));
    }
  };
  function update() {
    results.replaceChildren();
    for (const item of list(q.value.toLowerCase()).slice(0, 100)) {
      results.append(
        row(
          'chevron-right',
          item.label,
          () => {
            pick.close();
            item.run();
          },
          item.hint,
        ),
      );
    }
    if (!results.childElementCount) results.append(element('div', 'muted', 'No matches'));
    select(0);
  }
  pick.showModal();
  q.focus();
  q.oninput = update;
  update();
}
on('quick', () =>
  choose('Go to file', (q) =>
    [...files.keys(), ...(boardFile === undefined ? [] : [boardPath])]
      .filter((p) => display(p).toLowerCase().includes(q))
      .map((p) => ({ label: display(p), run: () => show(p) })),
  ),
);
on('target', () => {
  const targets = new Set(memberEntries(files.keys(), members()));
  const paths = new Set([...targets, ...files.keys()]);
  choose(targets.size ? 'Select project or entry file' : 'Select entry file', (q) =>
    [...paths]
      .filter((p) => writable(p) && !isConfig(p) && !isPeripheral(p) && p.toLowerCase().includes(q))
      .map((p) => ({
        label: display(p),
        hint: targets.has(p) ? (/\/lib\./.test(p) ? 'Library' : 'Application') : undefined,
        run: () => {
          invalidate();
          if (!isAsm(p)) entry = p;
          show(p);
          persist();
          check();
        },
      })),
  );
});
on('search', () =>
  choose('Find in workspace', (q) => {
    const matches: Choice[] = [];
    for (const [path, model] of files) {
      if (!q || !writable(path)) continue;
      for (const found of model.findMatches(q, false, false, false, null, false, 100 - matches.length)) {
        const { startLineNumber: line, startColumn: col } = found.range;
        matches.push({
          label: model.getLineContent(line).trim(),
          hint: display(path) + ':' + line,
          run: () => {
            show(path, line, col);
            editor.setSelection(found.range);
          },
        });
      }
      if (matches.length >= 100) break;
    }
    return matches;
  }),
);
for (const d of document.querySelectorAll('dialog'))
  d.onclick = (e) => {
    if (e.target === d) d.close();
  };

// Pins belong to the selected entry directory. Never reuse loaded files when
// the entry, manifest or lock changes, including an edit during a fetch.
type LibraryConfig = { manifest: string; workspace?:string; source?: string; lock?: string; pins: Map<string,string> };
let libraryConfig: LibraryConfig | undefined;
function configureLibraries(update = false) {
  const { manifest, lock } = configPaths(entry);
  const workspace = files.get(workspaceManifest)?.getValue();
  const source = files.get(manifest)?.getValue();
  const text = source === undefined ? undefined : files.get(lock)?.getValue();
  if (!update && libraryConfig?.manifest === manifest && libraryConfig.workspace === workspace && libraryConfig.source === source && libraryConfig.lock === text)
    return;
  const pins = readLock(text);
  if (library.files.has(active)) show(entry || [...files.keys()].find(writable)!);
  for (const path of library.files.keys()) discard(path);
  library = new Libraries(new Map(), update ? new Map() : pins);
  libraryConfig = { manifest, workspace, source, lock: text, pins };
}

function recordPins(lib: Libraries) {
  const config = libraryConfig;
  if (lib !== library || !config || config.source === undefined || !lib.pins.size) return;
  const { manifest, lock } = configPaths(entry);
  if (files.get(workspaceManifest)?.getValue() !== config.workspace || manifest !== config.manifest || files.get(manifest)?.getValue() !== config.source ||
      files.get(lock)?.getValue() !== config.lock) return;
  const commits = new Map(config.pins);
  for (const [key, pin] of lib.pins) commits.set(key, pin.commit);
  if ([...commits].every(([key, sha]) => config.pins.get(key) === sha)) return;
  const text = writeLock(commits);
  const model = files.get(lock);
  updating = true;
  try {
    if (model) model.setValue(text);
    else modelFor(lock, text);
    config.lock = text;
    config.pins = commits;
  } finally {
    updating = false;
  }
  if (folder) {
    if (originals.get(lock) !== text) dirty.add(lock);
    else dirty.delete(lock);
    notify('Updated ' + display(lock) + '. Open and save it to keep the pins on disk.');
  }
  persist();
  drawFiles();
}

type Image = { path: string; build?: Build; program: Program; addresses: LineAddresses };
function project() {
  const sources = new Map(library.files);
  for (const [p, v] of files) if (writable(p) && p !== entry && !isAsm(p) && !isPeripheral(p)) sources.set(p, v.getValue());
  return { entry, pins: library.pins, main: files.get(entry)?.getValue() ?? '', files: sources, loading: loadingLibrary };
}
let loadingLibrary = false;
const values = valueView(project);
let testWorker: Worker | undefined;
function endTests(message: string, failed = false) {
  testWorker?.terminate();
  testWorker = undefined;
  $('run-tests').textContent = 'Run tests';
  $('test-state').textContent = message;
  $('test-state').className = failed ? 'bad' : '';
}

function runTests() {
  if (testWorker) return endTests('Cancelled');
  const results = $('test-results');
  results.replaceChildren();
  if (!entry || isAsm(entry) || isPeripheral(entry)) return endTests('Select an Ember entry file first.');
  try { configureLibraries(); }
  catch (e) { return endTests('Invalid ember.lock: ' + String(e), true); }
  const selected = entry;
  const lib = library;
  const worker = new Worker(new URL('./test-worker.js', import.meta.url), {type:'module'});
  testWorker = worker;
  $('run-tests').textContent = 'Cancel';
  $('test-state').className = '';
  $('test-state').textContent = 'Testing ' + display(entry) + '…';
  const input = () => {
    const data = project();
    return projectInput(data.main, data.files, selected, undefined, data.pins);
  };
  const {root, library: libraryPath} = input();
  function report(location: TestLocation, label: string, failed: boolean) {
    const {file, at} = location;
    const path = !file || file === ENTRY || (libraryPath && file === '/lib.mbr')
      ? libraryPath ? root + libraryPath : selected
      : projectPath(file, root);
    const item = row(failed ? 'error' : 'pass', label, () => show(path, at.line, at.col),
      display(path) + ':' + at.line);
    item.classList.add(failed ? 'bad' : 'good');
    results.append(item);
  }
  worker.onerror = e => {
    if (worker === testWorker) endTests(e.message || 'Test worker failed to start.', true);
  };
  worker.onmessage = async ({data}: MessageEvent<TestReport | null>) => {
    if (worker !== testWorker) return;
    if (!data) return worker.postMessage(input());
    if (data.missing && !lib.files.has(data.missing)) {
      try {
        await lib.load(data.missing);
        if (worker !== testWorker) return;
        for (const [p, text] of lib.files) if (!files.has(p)) modelFor(p, text);
        worker.postMessage(input());
      } catch (e) {
        if (worker === testWorker) endTests(String(e), true);
      }
      return;
    }
    for (const d of data.diagnostics) report(d, d.reason, true);
    if (data.diagnostics.length) return endTests('Could not compile tests', true);
    recordPins(lib);
    let failed = 0;
    for (const c of data.cases) {
      if (c.failure) failed++;
      report(c.failure ?? c.location, c.name + (c.failure ? ' · ' + c.failure.reason : ''), !!c.failure);
    }
    endTests(data.cases.length ? (data.cases.length - failed) + ' passed · ' + failed + ' failed'
      : 'No tests found. Add @test fn name() { … } to ' + display(selected) + ' or a module.', !!failed);
  };
}
on('run-tests', runTests);
let image: Image | undefined,
  session: Image | undefined,
  version = 0;
let running = false,
  finished = false,
  tick = 0,
  steps = 0;
let panel = 'output',
  page = 0,
  follow = true;
let refreshDevices: (() => void)[] = [];
function log(text: string, cls = '') {
  const el = element('div', cls, text);
  el.prepend(element('span', 'log-time', new Date().toTimeString().slice(0, 8)));
  const out = $('output');
  out.append(el);
  if (out.childElementCount > 200) out.firstChild?.remove();
  out.scrollTop = out.scrollHeight;
}
function status(text: string, bad = false) {
  $('status').textContent = text;
  $('status').className = bad ? 'bad' : 'good';
  $('file-status').textContent = storeFailed
    ? 'Not saved'
    : text.replace(/^(Compiled|Assembled) .*? · (\d+ words).*/, '$1 · $2');
  $('file-status').classList.toggle('bad', bad || storeFailed);
}
function pane(view: string) {
  if (compact.matches) {
    endMenu();
    endEditing();
  }
  $('dock').hidden = false;
  closeDrawers();
  inspected = undefined;
  panel = view;
  for (const b of document.querySelectorAll<HTMLElement>('[data-view]'))
    b.classList.toggle('selected', b.dataset.view === view);
  const key = ['memory', 'stack'].includes(view)
    ? 'ram'
    : ['ast', 'tokens', 'machine'].includes(view)
      ? 'tree'
      : view;
  for (const p of ['ram', 'output', 'tree', 'problems', 'tests', 'value']) $(p).hidden = p !== key;
  follow = true;
  page = view === 'stack' ? session ? session.program.memoryBytes - session.program.stackBytes : STACK_BOTTOM : 0;
  if (key === 'ram') memory();
  if (key === 'tree') tree();
  if (key === 'value' && !compact.matches) input('value-expr').focus();
  document.querySelector('#dock .selected')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}
for (const b of document.querySelectorAll<HTMLElement>('[data-view]'))
  b.onclick = () => pane(b.dataset.view!);
function tree() {
  const view = $('tree'),
    build = image?.build;
  view.replaceChildren();
  if (panel === 'machine' && image) {
    view.textContent = image.program.words
      .map(
        (v, i) =>
          String(4 * i).padStart(6) + '    0x' + (v >>> 0).toString(16).padStart(8, '0') + '    ' + (v >>> 0),
      )
      .join('\n');
    return;
  }
  if (!build) {
    view.textContent = 'Build an Ember program to inspect this stage.';
    return;
  }
  let count = 0;
  function visit(n: Tree, depth: number) {
    if (++count > 4000) return;
    const at = sourceSpan(build!, n);
    const ty = build!.analysis?.types.get(n);
    const el = row('symbol-method', n.kind + ' ' + n.text + (ty ? ' → ' + ty : ''), () =>
      show(mapFile(at.file), at.line, at.col),
    );
    el.style.paddingLeft = 12 + depth * 16 + 'px';
    view.append(el);
    for (const child of n.children) visit(child, depth + 1);
  }
  if (panel === 'ast' && build.ast) visit(build.ast, 0);
  else
    view.textContent = build.tokens
      .slice(0, 4000)
      .map((t) => t.line + ':' + t.col + '    ' + t.kind.padEnd(14) + t.text)
      .join('\n');
  if (count > 4000 || (panel === 'tokens' && build.tokens.length > 4000))
    view.append('Showing first 4,000 items.');
}
const mapFile = (file?: string) => (file && file !== ENTRY ? file : entry);
function invalidate() {
  if (testWorker || $('test-results').childElementCount) {
    endTests('Run tests to check the current source.');
    $('test-results').replaceChildren();
  }
  version++;
  clearTimeout(pending);
  if (session) stop();
  image = undefined;
  values.clear();
  loadingLibrary = false;
}
function schedule() {
  clearTimeout(pending);
  if (!$('assembly').hidden) {
    $('mapping').textContent = 'Compiling…';
    sourceMarks.clear();
    asmMarks?.clear();
  }
  status('Checking…');
  pending = window.setTimeout(() => check(), 210);
}
function check(verbose = false, path = isAsm(active) ? active : entry) {
  clearTimeout(pending);
  if (session) stop();
  const stamp = ++version;
  image = undefined;
  const markers = new Map<string, M.editor.IMarkerData[]>();
  const problems = $('problems');
  problems.replaceChildren();
  function problem(file: string, line: number, col: number, text: string, length = 1) {
    const model = files.get(file);
    if (model) {
      line = Math.max(1, Math.min(model.getLineCount(), line));
      col = Math.max(1, Math.min(model.getLineMaxColumn(line), col));
      const list = markers.get(file) ?? [];
      list.push({
        severity: m.MarkerSeverity.Error,
        message: text,
        startLineNumber: line,
        startColumn: col,
        endLineNumber: line,
        endColumn: Math.max(col + 1, Math.min(col + length, model.getLineMaxColumn(line))),
      });
      markers.set(file, list);
    }
    const item = row(
      'error',
      text,
      () => show(model ? file : active, line, col),
      display(file) + ':' + line + ':' + col,
    );
    item.classList.add('bad');
    problems.append(item);
  }
  let checked: Build | undefined;
  let message = '',
    waiting = false;
  if (!hasProjectFiles()) {
    message = 'Empty workspace';
    finish(false);
    return;
  }
  try {
    if (isAsm(path)) {
      const addresses: LineAddresses = [];
      const program = assemble(files.get(path)!.getValue(), addresses);
      image = { path, addresses, program };
      message = 'Assembled ' + nameOf(path) + ' · ' + program.words.length + ' words';
    } else {
      try { configureLibraries(); }
      catch (e) {
        problem(configPaths(entry).lock, 1, 1, 'Invalid ember.lock: ' + String(e));
        finish(false);
        return;
      }
      const data = project();
      const build = compile(data.main, data.files, undefined, data.entry, data.pins);
      checked = build;
      if (build.missing && !library.files.has(build.missing)) {
        waiting = true;
        message = 'Loading ' + libraryName(build.missing);
        const lib = library;
        lib
          .load(build.missing)
          .then(() => {
            if (lib !== library) return;
            for (const [p, text] of lib.files) if (!files.has(p)) modelFor(p, text);
            if (stamp === version) check(verbose, path);
          })
          .catch((e) => {
            if (stamp !== version) return;
            problem(path, 1, 1, String(e));
            finish(false);
            status('Library unavailable', true);
            pane('problems');
          });
      } else {
        if (!build.error) recordPins(library);
        for (const d of build.diagnostics)
          problem(mapFile(d.at.file) || active, d.at.line, d.at.col, d.reason, d.at.end - d.at.start);
        if (build.program) {
          image = { path, build, addresses: build.addresses, program: build.program };
          message =
            'Compiled ' +
            nameOf(path) +
            ' · ' +
            build.program.words.length +
            ' words · ' +
            build.analysis?.functions.size +
            ' functions';
        } else if (build.library) message = 'Checked ' + display(build.library) + ' · no executable';
        if (!build.error && writable(active) && !isConfig(active) && active !== entry && !build.included.has(active))
          message += ' · ' + nameOf(active) + ' outside build';
      }
      if (files.has(generated) && files.get(generated)!.getValue() !== (build.assembly ?? '')) {
        syncing = true;
        try {
          files.get(generated)!.setValue(build.assembly ?? '');
        } finally {
          syncing = false;
        }
        bp.delete(generated);
        paintPoints(generated);
      }
    }
  } catch (e) {
    const text = e instanceof Error ? e.message : String(e);
    const match = text.match(/^Line (\d+): (.*)$/);
    problem(path || active, match ? +match[1] : 1, 1, match?.[2] ?? text, 1000);
  }
  function finish(loading: boolean) {
    const n = problems.childElementCount;
    $('count').textContent = String(n);
    $('count').classList.toggle('bad', n > 0);
    if (!n && !loading) problems.append(element('div', 'muted', 'No problems in the current build.'));
    for (const [p, model] of files) m.editor.setModelMarkers(model, 'ember', markers.get(p) ?? []);
    const sources = new Map([...files].filter(([p, model]) =>
      (p !== generated || active === generated) && !stdIndex.has(model) && !isConfig(p) && !isPeripheral(p),
    ));
    index = projectSymbols(sources, entry, checked).concat(...stdIndex.values());
    drawFiles();
    if (n) message = n + ' error' + (n === 1 ? '' : 's');
    status(message, n > 0);
    if (verbose || !$('output').childElementCount) log(message, n ? 'bad' : 'good');
    if (verbose && (n || !compact.matches)) pane(n ? 'problems' : 'output');
    liveAsm();
    loadingLibrary = loading;
    updateNumbers();
    if (panel === 'ast' || panel === 'tokens' || panel === 'machine') tree();
    controls();
  }
  finish(waiting);
  return image;
}
on('build', () => {
  invalidate();
  check(true);
  if (compact.matches && $('count').textContent === '0') pane('output');
});
on('refresh', () => {
  invalidate();
  if (!writable(active)) show(entry || [...files.keys()].find(writable)!);
  configureLibraries(true);
  check(true);
});
function updateNumbers() {
  const addresses = asmFile(active) && addressMode;
  $('addresses').textContent = addresses ? 'Show lines' : 'Show addresses';
  editor.updateOptions({
    lineNumbers: addresses ? (line) => String(image?.addresses[line - 1]?.start ?? '') : 'on',
    lineNumbersMinChars: addresses ? 6 : narrow.matches ? 2 : 3,
  });
}
on('addresses', () => {
  addressMode = !addressMode;
  updateNumbers();
});
on('source-link', () => {
  const line = editor.getPosition()?.lineNumber ?? 1;
  const from = active;
  const build = (session ?? image)?.build;
  if (from === generated) {
    const loc = build?.lines[line - 1];
    if (!loc || !build) {
      show(entry);
      return;
    }
    const span = sourceSpan(build, loc);
    show(mapFile(span.file), span.line, span.col);
  } else {
    btn('generated').click();
    if (active === generated && build) {
      const i = build.lines.findIndex((loc) => {
        if (!loc) return false;
        const span = sourceSpan(build, loc);
        return mapFile(span.file) === from && span.line === line;
      });
      if (i >= 0) show(generated, i + 1);
    }
  }
});
on('generated', () => {
  if (isAsm(active)) {
    notify('Open an Ember source file to see its generated assembly.');
    return;
  }
  const assembly = (session ?? check())?.build?.assembly;
  if (!assembly) {
    pane('problems');
    return;
  }
  if (!files.has(generated)) modelFor(generated, assembly);
  show(generated);
  updateNumbers();
  if (session) paintPc();
});

function paintPoints(path: string) {
  const model = files.get(path)!;
  const ids = model.deltaDecorations(
    bpIds.get(path) ?? [],
    (bp.get(path) ?? []).map((line) => ({
      range: new m.Range(line, 1, line, 1),
      options: {
        glyphMarginClassName: 'break-mark',
        glyphMarginHoverMessage: { value: 'Remove breakpoint' },
        stickiness: m.editor.TrackedRangeStickiness.NeverGrowsWhenTypingAtEdges,
      },
    })),
  );
  bpIds.set(path, ids);
  $('points').replaceChildren();
  for (const [file, lines] of bp)
    for (const line of lines) {
      const b = row('debug-breakpoint', nameOf(file), () => show(file, line), String(line));
      const remove = element('span');
      remove.title = 'Remove breakpoint';
      remove.append(icon('close'));
      remove.onclick = (e) => {
        e.stopPropagation();
        toggle(file, line);
      };
      b.append(remove);
      $('points').append(b);
    }
  if (!$('points').childElementCount)
    $('points').append(element('div', 'muted', 'Click the gutter to set a breakpoint.'));
}
const stops = new Set<number>(),
  asmLines = new Map<number, number>();
function updateStops() {
  stops.clear();
  const s = session;
  if (!s) return;
  const entries = new Set([...(s.build?.analysis?.functions.values() ?? [])].map((f) => f.entry));
  const visited = new Set<string>();
  for (const [pc, line] of asmLines) {
    if (entries.has(pc)) visited.clear();
    if (bp.get(s.build ? generated : s.path)?.includes(line) && s.addresses[line - 1]?.start === pc)
      stops.add(pc);
    const loc = s.build?.locations[pc];
    if (!loc || !s.build) continue;
    const at = sourceSpan(s.build, loc),
      file = mapFile(at.file);
    const key = file + ':' + at.line;
    if (bp.get(file)?.includes(at.line) && !visited.has(key)) {
      stops.add(pc);
      visited.add(key);
    }
  }
  simulation?.breakpoints(stops);
}
function toggle(path: string, line: number) {
  const lines = new Set(bp.get(path));
  if (lines.has(line)) lines.delete(line);
  else lines.add(line);
  bp.set(
    path,
    [...lines].sort((a, b) => a - b),
  );
  paintPoints(path);
  updateStops();
  persist();
}
editor.onMouseDown((e) => {
  if (e.target.type === m.editor.MouseTargetType.GUTTER_GLYPH_MARGIN && e.target.position)
    toggle(active, e.target.position.lineNumber);
});
function pointer() {
  if (!session) return;
  const pc = cpu.pc() >>> 0,
    build = session.build;
  if (!build || active === generated)
    return { path: build ? generated : session.path, line: asmLines.get(pc) };
  const loc = build.locations[pc];
  if (!loc) return;
  const at = sourceSpan(build, loc);
  return { path: mapFile(at.file), line: at.line };
}
function paintPc() {
  const loc = pointer();
  execution.set(
    loc?.line && loc.path === active && !finished
      ? [
          {
            range: new m.Range(loc.line, 1, loc.line, 1),
            options: { isWholeLine: true, className: 'line-pc' },
          },
        ]
      : [],
  );
}
const debugTools = document.querySelector<HTMLElement>('.controls')!;
function positionControls() {
  const inline = compact.matches && session && !finished;
  if (inline && debugTools.parentElement !== $('touchbar')) $('touchbar').append(debugTools);
  if (!inline && debugTools.parentElement !== $('inspector'))
    $('inspector').firstElementChild!.after(debugTools);
  $('continue').hidden = compact.matches && running;
  $('pause').hidden = compact.matches && !running;
}
function controls() {
  positionControls();
  const paused = session && !running && !finished;
  btn('continue').disabled = !paused;
  btn('pause').disabled = !running;
  btn('reset').disabled = btn('stop').disabled = !session;
  btn('over').disabled = btn('into').disabled = btn('step').disabled = !paused;
  btn('out').disabled = !paused || !cpu.call_depth();
  const canBuild = !running && hasProjectFiles();
  for (const id of ['debug', 'run', 'build']) btn(id).disabled = !canBuild;
  $('state').textContent = !session ? 'Idle' : finished ? 'Halted' : running ? (cpu.parked() ? 'Waiting' : 'Running') : 'Paused';
}
on('open-memory', () => pane('memory'));
on('open-stack', () => pane('stack'));
let inspected: number | undefined;
function memory() {
  if ($('ram').hidden || $('dock').hidden) return;
  const table = $('cells');
  table.replaceChildren();
  if (!session) {
    table.append(element('caption', 'muted', 'Run or debug a program to inspect memory.'));
    return;
  }
  if (panel === 'stack' && !session.program.stackEnabled) {
    table.append(element('caption', 'muted', 'Stack disabled by @conf:noStack.'));
    return;
  }
  const MEMORY_BYTES = session.program.memoryBytes;
  const STACK_BOTTOM = MEMORY_BYTES - session.program.stackBytes;
  const width = +input('unit').value;
  const stack = panel === 'stack',
    start = stack ? STACK_BOTTOM : 0;
  const sp = cpu.register_sp() >>> 0,
    pc = cpu.pc() >>> 0;
  if (follow) page = stack ? sp : pc;
  const size = width * 4;
  page = Math.max(start, Math.floor(Math.min(MEMORY_BYTES - 1, Math.max(page, start)) / size) * size);
  if (follow && stack) page = Math.max(start, Math.min(page, MEMORY_BYTES - 8 * size));
  const head = element('tr');
  for (const text of ['Address', '+0', '+' + width, '+' + 2 * width, '+' + 3 * width])
    head.append(element('th', '', text));
  table.append(head);
  for (let a = page; a < Math.min(page + size * 16, MEMORY_BYTES); a += size) {
    const tr = element('tr');
    tr.append(element('th', '', String(a)));
    for (let i = a; i < Math.min(MEMORY_BYTES,a + size); i += width) {
      const n = width === 1 ? cpu.memory_byte(i) : cpu.memory_read(i) >>> 0;
      const td = element(
        'td',
        i === pc ? 'pc' : session.program.stackEnabled && i === sp ? 'sp' : '',
        formatWord(n, input('format').value as Parameters<typeof formatWord>[1], cpu, width),
      );
      if (i === inspected) td.classList.add('inspected');
      td.title = 'Address ' + i + ' · ' + n;
      tr.append(td);
    }
    table.append(tr);
  }
}
$('jump').onsubmit = (e) => {
  e.preventDefault();
  if (!session) return;
  const n = lookupAddress(input('address').value, session.program.symbols);
  if (n === undefined || n >= session.program.memoryBytes || (panel === 'stack' && n < session.program.memoryBytes - session.program.stackBytes)) {
    notify('Unknown address or label');
    return;
  }
  follow = false;
  page = inspected = n;
  memory();
};
on('previous', () => {
  follow = false;
  page -= 64 * +input('unit').value;
  memory();
});
on('next', () => {
  follow = false;
  page += 64 * +input('unit').value;
  memory();
});
$('unit').onchange = $('format').onchange = memory;
const renderFrames = frameInspector(
  mapFile,
  show,
  (address, bytes) => {
    input('unit').value = bytes < 4 || address % 4 ? '1' : '4';
    pane('memory');
    input('address').value = String(address);
    follow = false;
    inspected = page = address;
    memory();
    const cell = $('cells').querySelector('td.inspected');
    cell?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  },
);
const registerNames = ['a', 'b', 'c', 'd', 'e', 'f', 'pc', 'sp', 's', 'cause'] as const;
function refresh() {
  for (const f of refreshDevices) f();
  for (const id of registerNames) {
    const el = $('reg-' + id);
    const value = session ? String((id === 'pc' ? cpu.pc() : cpu[`register_${id}` as const]()) >>> 0) : '0';
    if (id === 'cause') {
      const code = Number(value);
      const kind = ['Outside handler', 'IRQ ' + (code & 255), 'INT ' + (code & 255)][code >>> 8];
      el.title = kind + ' (0x' + code.toString(16) + ')';
    }
    el.classList.toggle('good', el.textContent !== value && !!session);
    el.textContent = value;
  }
  renderFrames(cpu, session?.build, !!session, running, finished);
  $('devices').closest('details')!.hidden = !!session && !board?.parts.length && !board?.nodes?.length && !board?.banks?.length;
  memory();
  controls();
}
function stop() {
  simulation?.close();
  simulation=undefined;
  cpu=localCpu;
  tick++;
  session = undefined;
  running = finished = false;
  steps = 0;
  refreshDevices = [];
  $('devices').textContent = 'Run a program to connect devices.';
  execution.clear();
  refresh();
}
function pause(text: string, bad = false) {
  running = false;
  tick++;
  const loc = pointer();
  if (loc?.line && !finished) show(loc.path, loc.line);
  paintPc();
  refresh();
  status(text, bad);
  log(text + ' · PC ' + (cpu.pc() >>> 0) + ' · ' + steps + ' steps', bad ? 'bad' : '');
  if (bad) pane('output');
}
function resume(mode?: StepMode | 'instruction', first = false) {
  if (!session || running || finished) return;
  const s = session,
    start = steps,
    limit = s.program.words.length * 4;
  const single = mode === 'instruction' || (!s.build && mode && mode !== 'out');
  const arrived = mode && mode !== 'instruction' ? stepDestination(mode, cpu, s.build) : undefined;
  running = true;
  controls();
  execution.clear();
  status(cpu.parked() ? 'Waiting for interrupt' : 'Running');
  if(simulation){simulation.resume(stops,first,mode);return;}
  const token = ++tick;
  function batch() {
    if (token !== tick) return;
    const batchSize=2048;
    for (let i = 0; i < batchSize; i++) {
      const at = cpu.pc() >>> 0;
      if (stops.has(at) && (first || steps > start)) return pause('Breakpoint');
      if (steps > start && (single || arrived?.(at))) return pause('Paused');
      if (mode && steps - start >= 100000) return pause('Step limit reached');
      const code = cpu.step();
      steps += cpu.retired();
      if (cpu.parked()) return pause('Waiting for interrupt. No board connected.');
      if (code !== 1 || cpu.pc() >>> 0 >= limit) {
        finished = true;
        const reason =
          code === 12 && !s.build?.faults.has(cpu.pc())
            ? 'Program halted'
            : instructionStatus(code, cpu, limit, s.build);
        return pause(reason, code > 1 && (code !== 12 || !!s.build?.faults.has(cpu.pc())));
      }
    }
    refresh();
    window.setTimeout(batch,12);
  }
  batch();
}
function start(run: boolean, reset = false) {
  if (boardFile !== undefined && !board) {
    show(boardPath);
    return notify('Fix and save board.toml before running.');
  }
  const s = reset ? session : check(true);
  if (!s) return;
  endMenu();
  endEditing();
  if (!s.program.words.length) {
    notify('Program is empty.');
    return;
  }
  stop();
  try {
    loadImage(cpu, s.program, s.build);
    if(board){
      simulation=new BoardSession(cpu,board,s.program,s.build,p=>files.get(p)?.getValue(),f=>{
        steps=f.instructions;
        if (!f.reason) {
          if (running && ($('state').textContent === 'Waiting') !== !!cpu.parked()) {
            status(cpu.parked() ? 'Waiting for interrupt' : 'Running');
          }
          refresh();
          return;
        }
        simulation?.paused();
        if(f.code===undefined)return pause(f.reason);
        finished=true;
        const code=f.code,limit=s.program.words.length*4;
        const reason=code===12&&!s.build?.faults.has(cpu.pc())?'Program halted':
          instructionStatus(code,cpu,limit,s.build);
        pause(reason,code>1&&(code!==12||!!s.build?.faults.has(cpu.pc())));
      },message=>{stop();status('Board error',true);log(message,'bad');pane('output');notify(message);});
      cpu=simulation.cpu;
    }
  } catch (e) {
    error(e);
    return;
  }
  session = s;
  asmLines.clear();
  s.addresses.forEach((range, line) => {
    if (range) for (let pc = range.start; pc <= range.end; pc += 4) asmLines.set(pc, line + 1);
  });
  $('devices').classList.toggle('hw-widgets',!!board);
  $('devices').replaceChildren();
  if (board && !board.nodes?.length) $('devices').textContent = 'Empty board. Add devices in Hardware.';
  refreshDevices = simulation ? [() => simulation?.refreshControls(running)] : [];
  updateStops();
  closeDrawers();
  closeChat();
  if (!compact.matches) $('inspector').hidden = false;
  updateToggles();
  refresh();
  if (run) {
    resume(undefined, true);
    if (
      compact.matches &&
      (board?.parts.length || board?.nodes?.length) &&
      (running || (finished && !$('status').classList.contains('bad')))
    ) {
      $('inspector').hidden = false;
      updateToggles();
    }
  } else pause('Paused');
}
async function saveBoard(next: Board, demo: boolean, generated?: { path: string; text: string }, sourceText?: string) {
  if (saving || savingBoard) throw Error('Wait for the current save to finish.');
  if (boardConflict && !confirm('Someone changed the shared board. Replace their board with this draft?')) throw Error('Save cancelled.');
  boardConflict = false;
  const created = expandDevices(next, files.keys());
  if (generated) created.set(generated.path, generated.text);
  const text = created.size ? boardText(next) : sourceText ?? boardText(next);
  const dir = folder;
  savingBoard = true;
  try {
    if (!dir) {
      writeBrowserWorkspace(text, created);
      storeFailed = false;
    } else if (demo) {
      // Running an example must never overwrite the user's files.
      if (text === originals.get(boardPath)) dirty.delete(boardPath);
      else dirty.add(boardPath);
    } else {
      const sources = new Set(next.nodes?.map(node => node.source));
      const edits = [...sources].filter(path => dirty.has(path));
      if (edits.length && !confirm('Save these peripherals with board.toml?\n\n' + edits.join('\n')))
        throw Error('Save cancelled. Your edits are still open.');
      // Check for a board conflict before writing dependencies. Save the manifest last.
      if (edits.length || created.size) await checkLocal(dir, 'board.toml', originals.get(boardPath));
      for (const path of created.keys()) await checkLocal(dir, path.slice(1), originals.get(path));
      for (const path of edits) {
        const model = files.get(path)!;
        const source = content(model);
        await saveLocal(dir, path, originals.get(path), source);
        originals.set(path, source);
        if (content(model) === source) dirty.delete(path);
      }
      for (const [path, code] of created) {
        await saveLocal(dir, path, originals.get(path), code);
        originals.set(path, code);
      }
      await saveLocal(dir, boardPath, originals.get(boardPath), text);
      originals.set(boardPath, text);
      legacyDiskBoard = false;
      dirty.delete(boardPath);
    }
    for (const [path, code] of created) {
      modelFor(path, code);
      if (dir && demo) dirty.add(path);
    }
    activateBoard(next);
    boardFile = text;
  } finally {
    savingBoard = false;
    if (dir || sharing) persist();
    drawFiles();
  }
}

boardSection.ontoggle = () => {
  if (boardSection.open && !boardSelected) btn('hardware').click();
};
const hardwareTab = hardware(
  $('hardware'),
  (demo, file) => {
    invalidate();
    if (!demo || !file) return check();
    const path = availablePath(files, file);
    if (!isAsm(path)) entry = path;
    add(path, demo);
    start(true);
  },
  () => [...files.keys()].filter(p => writable(p) && isPeripheral(p)),
  (path, text, program) => {
    entry = availablePath(files, '/counter.mbr');
    add(entry, program);
    show(path);
  },
  path => files.get(path)?.getValue(),
  {
    save: saveBoard,
    text: () => boardFile,
    editText: (area, changed) => {
      if (matchMedia('(pointer: coarse)').matches || navigator.maxTouchPoints > 0) {
        const input = document.createElement('textarea');
        input.setAttribute('aria-label', 'board.toml source');
        input.setAttribute('autocorrect', 'off');
        input.autocapitalize = 'none';
        input.spellcheck = false;
        input.oninput = changed;
        area.append(input);
        let crlf = false;
        return {
          read: () => crlf ? input.value.replaceAll('\n', '\r\n') : input.value,
          write: (text) => {
            crlf = text.includes('\r\n');
            input.value = text;
          },
          dispose: () => input.remove(),
        };
      }
      const code = m.editor.create(area, {
        language: 'ember-toml', theme: 'ember-coal', ariaLabel: 'board.toml source',
        automaticLayout: true, minimap: { enabled: false }, scrollBeyondLastLine: false,
        lineNumbersMinChars: 3, fontFamily: 'EmberMono, monospace', fontSize: 14,
        lineHeight: 24, padding: { top: 10, bottom: 10 }, wordWrap: 'on', occurrencesHighlight: 'off',
      });
      code.onDidChangeModelContent(changed);
      return {
        read: () => content(code.getModel()!),
        write: (text) => code.setValue(text),
        dispose: () => code.dispose(),
      };
    },
    local: () => !!folder,
    area: $('board-editor'),
    outline: $('board-outline'),
    row,
    directory,
    show: openBoard,
    source: show,
    changed: (modified, count) => {
      if (boardDirty === modified && boardCount === count) return;
      boardDirty = modified;
      boardCount = count;
      drawFiles();
    },
  },
);
on('run', () => start(true));
on('debug', () => start(false));
on('reset', () => start(false, true));
on('stop', () => {
  stop();
  status('Stopped');
  log('Session stopped');
});
on('pause', () => simulation?simulation.pause():pause('Paused'));
on('continue', () => resume());
for (const id of ['over', 'into', 'out', 'step'] as const)
  on(id, () => resume(id === 'step' ? 'instruction' : id));

function closeDrawers() {
  if (narrow.matches) $('sidebar').hidden = true;
  if (compact.matches) $('inspector').hidden = true;
  updateToggles();
}
const plainText = nativeEditor(m, editor);
let editorHeight = editor.getLayoutInfo().height;
editor.onDidLayoutChange(({ height }) => {
  const shrank = height < editorHeight;
  editorHeight = height;
  if (shrank && compact.matches && editor.hasTextFocus()) {
    const cursor = editor.getPosition();
    if (cursor) editor.revealPosition(cursor, m.editor.ScrollType.Immediate);
  }
});
editor.onDidFocusEditorText(() => {
  if (compact.matches) {
    endMenu();
    $('dock').hidden = true;
    // Monaco resolves the initial tap using the pre-focus editor coordinates.
    requestAnimationFrame(() => {
      if (compact.matches && editor.hasTextFocus() && $('chat').hidden)
        document.body.classList.add('editing');
    });
    updateToggles();
  }
});
function endMenu() {
  document.body.classList.remove('file-tools');
  $('file-menu').setAttribute('aria-expanded', 'false');
}
function endEditing() {
  plainText.close();
  document.body.classList.remove('editing');
  if (editor.hasTextFocus()) (document.activeElement as HTMLElement)?.blur();
}
on('file-menu', () => {
  if (boardSelected) return active ? show(active) : closeBoard();
  closeDrawers();
  const open = document.body.classList.toggle('file-tools');
  $('file-menu').setAttribute('aria-expanded', String(open));
  if (open) document.querySelector('#tabs .active')?.scrollIntoView({ inline: 'nearest', block: 'nearest' });
});
on('done-edit', endEditing);
on('edit-definition', () => {
  const target = definition(index, editor.getModel()!, editor.getPosition()!);
  if (!target) return notify('No definition found at the cursor.');
  endEditing();
  show(pathOf(target.model), target.line, target.col);
});
on('edit-chat', () => {
  endEditing();
  chat.open(editor);
});
$('edit-undo').onmousedown = (e) => e.preventDefault();
on('edit-undo', () => {
  editor.focus();
  if (!room.undo(false)) editor.trigger('toolbar', 'undo', null);
});
$('tabs').addEventListener('click', endMenu);
$('crumb').addEventListener('click', endMenu);
$('symbols').append(element('button', '', 'Redo'));
const redo = $('symbols').firstElementChild as HTMLButtonElement;
redo.replaceChildren(icon('redo'));
redo.setAttribute('aria-label', 'Redo');
redo.onmousedown = (e) => e.preventDefault();
redo.onclick = () => {
  editor.focus();
  if (!room.undo(true)) editor.trigger('toolbar', 'redo', null);
};
const docs = element('button', '');
docs.id = 'edit-docs';
docs.title = 'Show documentation at cursor';
docs.setAttribute('aria-label', docs.title);
docs.append(icon('book'));
docs.onmousedown = (e) => e.preventDefault();
docs.onclick = () => {
  editor.focus();
  editor.trigger('toolbar', 'editor.action.showHover', undefined);
};
$('symbols').append(docs);
on('shade', closeDrawers);
on('panels', () => {
  closeChat();
  btn('reveal').click();
});
on('breakpoint', () => toggle(active, editor.getPosition()!.lineNumber));
for (const action of ['undo', 'redo']) on(action, () => {
  if (!room.undo(action === 'redo')) editor.trigger('toolbar', action, null);
});
for (const key of [
  'Tab',
  '{',
  '}',
  '(',
  ')',
  '[',
  ']',
  ':',
  ';',
  '=',
  '&',
  '*',
  '<',
  '>',
  '|',
  '_',
  '/',
  '!',
  '"',
]) {
  const button = element('button', '', key);
  button.onmousedown = (e) => e.preventDefault();
  button.onclick = () => {
    editor.focus();
    if (key === 'Tab') editor.trigger('toolbar', 'tab', null);
    else editor.trigger('toolbar', 'type', { text: key });
  };
  $('symbols').append(button);
}
function updateToggles() {
  $('shade').hidden = !(
    (narrow.matches && !$('sidebar').hidden) ||
    (compact.matches && !$('inspector').hidden)
  );
  $('panels').classList.toggle('selected', !$('dock').hidden && $('shade').hidden);
  $('explore').classList.toggle('selected', !$('sidebar').hidden);
  $('cpu').classList.toggle('selected', !$('inspector').hidden);
}
on('explore', () => {
  if (compact.matches) closeChat();
  $('sidebar').hidden = !$('sidebar').hidden;
  if (narrow.matches) $('inspector').hidden = true;
  updateToggles();
});
on('cpu', () => {
  if (!$('chat').hidden) {
    restoreInspector = false;
    closeChat();
  }
  $('inspector').hidden = !$('inspector').hidden;
  if (narrow.matches) $('sidebar').hidden = true;
  updateToggles();
});
on('close-debug', () => btn('cpu').click());
on('collapse', () => btn('reveal').click());
on('reveal', () => {
  if ($('dock').hidden || !$('shade').hidden) pane(panel);
  else $('dock').hidden = true;
  updateToggles();
});
on('status', () => pane($('count').textContent === '0' ? 'output' : 'problems'));
function viewport() {
  const v = window.visualViewport;
  if (v && v.scale === 1) {
    document.documentElement.style.setProperty('--visible-height', v.height + 'px');
    document.documentElement.style.setProperty('--visible-top', v.offsetTop + 'px');
  }
}
window.visualViewport?.addEventListener('resize', viewport);
window.visualViewport?.addEventListener('scroll', viewport);
function responsive() {
  endMenu();
  endEditing();
  viewport();
  editor.updateOptions({
    wordWrap: narrow.matches ? 'on' : 'off',
    wrappingIndent: 'same',
    fontSize: narrow.matches ? 13 : 14,
    lineHeight: narrow.matches ? 21 : 24,
    folding: !narrow.matches,
    lineDecorationsWidth: narrow.matches ? 9 : 10,
  });
  updateNumbers();
  positionControls();
  $('sidebar').hidden = narrow.matches;
  $('inspector').hidden = compact.matches || !$('chat').hidden;
  updateToggles();
}
narrow.onchange = compact.onchange = responsive;
for (const dim of ['height', 'width']) {
  const grip = $(dim);
  grip.onpointerdown = (e) => {
    grip.setPointerCapture(e.pointerId);
    grip.onpointermove = (ev) => {
      const size =
        dim === 'width'
          ? Math.max(165, Math.min(ev.clientX - 49, innerWidth * 0.38))
          : Math.max(105, $('center').getBoundingClientRect().bottom - ev.clientY);
      document.documentElement.style.setProperty(dim === 'width' ? '--side' : '--lower', size + 'px');
    };
  };
  grip.onlostpointercapture = () => (grip.onpointermove = null);
}
const keys: Record<string, string> = {
  quick: 'Ctrl+P',
  new: 'Ctrl+N',
  save: 'Ctrl+S',
  search: 'Ctrl+Shift+F',
  build: 'Ctrl+Shift+B',
  debug: 'F5',
  run: 'Ctrl+F5',
  pause: 'F6',
  over: 'F10',
  into: 'F11',
  out: 'Shift+F11',
  stop: 'Shift+F5',
  explore: 'Ctrl+B',
  reveal: 'Ctrl+J',
};
for (const [label, key] of Object.entries({
  'Command palette': 'F1',
  'Toggle breakpoint': 'F9',
  'Go to definition': 'F12',
  'Find / replace': 'Ctrl+F / Ctrl+H',
  Suggest: 'Ctrl+Space',
  'Editor actions': 'Ctrl+Shift+P',
  ...Object.fromEntries(Object.entries(keys).map(([id, key]) => [btn(id).title.split(' (')[0], key])),
})) {
  const item = element('div', '', label);
  item.append(element('kbd', '', key));
  $('keys').append(item);
}
on('help', () => dialog('shortcuts').showModal());
on('commands', () =>
  choose('Run a command', (q) =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('button[id][title]'))
      .filter((b) => !b.hidden && !b.disabled && b.id !== 'commands' && b.title.toLowerCase().includes(q))
      .map((b) => ({ label: b.title, run: () => b.click() })),
  ),
);
window.addEventListener(
  'keydown',
  (e) => {
    if (e.target instanceof Element && e.target.closest('.crt-input')) return;
    if (e.altKey || document.querySelector('dialog[open]')) return;
    if (compact.matches && !$('chat').hidden) {
      if (e.key === 'Escape') {
        if (btn('chat-done').getClientRects().length) btn('chat-done').click();
        else closeChat();
      }
      return;
    }
    if (e.key === 'Escape' && document.body.classList.contains('editing')) {
      endEditing();
      return;
    }
    const key = (e.ctrlKey || e.metaKey ? 'Ctrl+' : '') + (e.shiftKey ? 'Shift+' : '') + e.key.toUpperCase();
    if (sharing && (editor.hasTextFocus() || e.target === $('native-text')) &&
        ['Ctrl+Z','Ctrl+Shift+Z','Ctrl+Y'].includes(key) && room.undo(key !== 'Ctrl+Z')) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    const id = Object.keys(keys).find((id) => keys[id].toUpperCase() === key.toUpperCase());
    if (!id && !['F1', 'F9', 'Ctrl+Shift+P'].includes(key)) return;
    e.preventDefault();
    e.stopPropagation();
    if (key === 'F9') btn('breakpoint').click();
    else if (key === 'Ctrl+Shift+P') editor.trigger('ide', 'editor.action.quickCommand', null);
    else if (key === 'F5' && session && !finished) btn('continue').click();
    else btn(id ?? 'commands').click();
  },
  true,
);
for (const name of registerNames) {
  const reg = element('div', '', name.toUpperCase()),
    value = element('b', '', '0');
  value.id = 'reg-' + name;
  reg.append(value);
  $('registers').append(reg);
}
$('dock').hidden = compact.matches;
responsive();
stop();
function receiveWorkspace(shared: SharedProject, initial: boolean, renames: Map<string,string>) {
  const remote = shared.files;
  const root = typeof shared.entry === 'string' && remote.has(shared.entry) &&
    /\.(mbr|ember)$/i.test(shared.entry) ? shared.entry : primaryEntry(remote.keys(), workspaceMembers(remote.get(workspaceManifest)));
  if (initial) {
    workspace({version:2, entry:root, files:[...remote], active:root, tabs:[], breakpoints:[]});
    return;
  }
  const current = renames.get(active) ?? active;
  const wasBoard = boardSelected;
  const raw = remote.get(boardPath);
  let openHardware = false;
  updating = true;
  try {
    invalidate();
    for (const p of [...files.keys()]) {
      if (!writable(p) || remote.has(p)) continue;
      if (active === p) {
        editor.setModel(null);
        active = '';
      }
      discard(p);
    }
    entry = root;
    for (const [p,value] of remote) {
      if (p === boardPath) continue;
      const model = files.get(p);
      if (!model) modelFor(p,value);
      else if (content(model) !== value) {
        // Keep the model, scroll position, breakpoints and selections alive.
        const before = model.getValue(m.editor.EndOfLinePreference.LF);
        const after = value.replace(/^\uFEFF/,'').replace(/\r\n?/g,'\n');
        if (before !== after) {
          const edit = textChange(before,after);
          model.applyEdits([{range:m.Range.fromPositions(edit.start,edit.end),text:edit.text}]);
        }
        if (content(model) !== value) model.setValue(value);
      }
      if (folder) {
        if (originals.get(p) === value) dirty.delete(p);
        else dirty.add(p);
      }
    }
    if (raw !== boardFile) {
      boardFile = raw;
      try { activateBoard(raw === undefined ? undefined : parseBoard(raw)); }
      catch { activateBoard(); }
      if (folder) {
        if (raw === originals.get(boardPath)) dirty.delete(boardPath);
        else dirty.add(boardPath);
      }
      if (boardDirty || savingBoard) {
        boardConflict = true;
        notify('Hardware changed remotely. Reopen the board to see it, or save your draft to replace it.');
      } else {
        openHardware = wasBoard && raw !== undefined;
        resetBoardTab();
      }
    }
    if (!active) {
      const path = files.has(current) ? current : entry || [...files.keys()].find(writable);
      if (path && !boardSelected) show(path);
    }
    if (openHardware) show(boardPath);
  } finally { updating = false; }
  persist();
  drawFiles();
  schedule();
}
const room = collaboration({
  editor, notify,
  lineHeight: () => editor.getOption(m.editor.EditorOption.lineHeight),
  forkName: () => {
    const names = new Set(localWorkspaces(localStorage).map(w => w.name.toLowerCase()));
    let name = 'Local copy';
    for (let n = 2; names.has(name.toLowerCase()); n++) name = 'Local copy ' + n;
    return name;
  },
  fork: name => {
    if (!guest) throw Error('Only guests can fork this session.');
    const project = projectSnapshot([...workspaceSnapshot()]);
    const id = createFork(localStorage, name, project);
    history.replaceState(null, '', location.pathname + location.search + '#local=' + id);
    // The draft and any new peripheral files are now in the fork.
    boardDirty = false;
  },
  selected: () => boardSelected ? boardPath : writable(active) ? active : '',
  allowed: p => p.startsWith('/') && supported(p) && !/[\\\0]/.test(p) &&
    p.slice(1).split('/').every(s => !!s && s !== '.' && s !== '..'),
  snapshot: () => {
    const sources = new Map(workspaceFiles());
    if (boardFile !== undefined) sources.set(boardPath,boardFile);
    return {files:sources,entry};
  },
  receive: receiveWorkspace,
  jump: (path,offset) => {
    if (path === boardPath) return show(boardPath);
    const pos = files.get(path)?.getPositionAt(offset);
    if (pos) show(path,pos.lineNumber,pos.column);
  },
  lock: on => {
    if (on && (boardDirty || savingBoard || saving)) throw Error('Finish saving or apply hardware changes before sharing.');
    sharing = on;
    for (const id of ['new-workspace','folder','empty-folder','browser','recover']) btn(id).disabled = on;
  },
},invite);
window.addEventListener('hashchange', () => {
  if (/^#share=[0-9a-f]{64}$/.test(location.hash) || /^#local=[0-9a-f]{32}$/.test(location.hash) ||
      (!location.hash && (guest || localId))) location.reload();
});
if (guest) workspace({version:2, files:[], active:'', tabs:[], breakpoints:[]});
else restore();
// Load independently so missing reference data never blocks editing or builds.
const stdURL = new URL('./ide-stdlib.json', import.meta.url);
stdURL.search = new URL(import.meta.url).search;
void fetch(stdURL).then(async response => {
  if (!response.ok) throw Error('Missing stdlib');
  stdlib = await response.json() as StdLibrary;
  installStdlib();
  index = index.concat(...stdIndex.values());
  drawFiles();
}).catch(() => notify('Standard library reference unavailable. Reload to retry.'));
log(
  compact.matches
    ? 'Tap Debug to step through code. Tap the gutter to set a breakpoint.'
    : 'F5 to debug · F9 to toggle a breakpoint · F1 for commands',
);
