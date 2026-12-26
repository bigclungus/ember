import {board} from './board.js';
import {hardware} from './hardware.js';
import {silence,mountBoard} from './peripherals.js';
import { studio } from './studio.js';
import { mountDevices, loadImage, instructionStatus } from './runtime.js';
import { type Build } from './compiler.js';
import { createDebugger, stepDestination, type StepMode } from './debugger.js';
import { assemble, type Device, type LineAddresses } from './assembler.js';
import { programStorage, readSetting, writeSetting } from './program-storage.js';
import { instance } from './toolchain.js';
import { cpuExports, type Cpu } from './cpu.js';

function $(id: string): HTMLElement {
  const element = document.getElementById(id);
  if (!element) throw new Error(`Missing #${id}`);
  return element;
}

function field<K extends keyof HTMLElementTagNameMap>(id: string, tag: K): HTMLElementTagNameMap[K] {
  const element = $(id);
  if (element.localName !== tag) throw new Error(`Expected ${tag} for #${id}`);
  return element as HTMLElementTagNameMap[K];
}

const editor = field('program', 'textarea');
const slotSelect = field('program-slot', 'select');
const saveSlot = field('save-slot', 'button');
const loadSlot = field('load-slot', 'button');
loadSlot.disabled = true; // Opening a slot triggers assembly, which needs the WASM encoder.
const status = $('status');
const load = field('load', 'button');
const step = field('step', 'button');
const run = field('run', 'button');
const stop = field('stop', 'button');
let inspector: ReturnType<typeof createDebugger> | undefined;
let cpu: Cpu;
let ui: ReturnType<typeof studio> | undefined;
let snapshot: { text: string; build?: Build } | undefined;
let runId = 0;
let length = 0;
let ready = false;
let running = false;
let loaded = false;
let lineAddresses: LineAddresses = [];
let devices: Device[] = [];
let refreshDevices: Array<() => void> = [];
const editorShell = document.querySelector<HTMLElement>('.editor-shell');
if (!editorShell) throw new Error('Missing editor shell');
const editorStyle = editorShell.style;
const gutter = $('gutter');
const highlights = $('highlights');

const lineNumbers = field('line-numbers', 'input');
const instructionNumbers = field('instruction-numbers', 'input');
const gutterKey = 'gutter';
try {
  if (readSetting(window.localStorage, gutterKey) === 'instructions') instructionNumbers.checked = true;
} catch { /* Use the default when storage is unavailable. */ }

function updateLines() {
  const current = loaded && cpu && snapshot?.text === editor.value ? cpu.pc() >>> 0 : null;
  const rows = editor.value.split(/\r?\n/);
  const showAddresses = instructionNumbers.checked;
  let width = 5;
  gutter.replaceChildren();
  highlights.replaceChildren();
  for (let i = 0; i < rows.length; i++) {
    const range = lineAddresses[i];
    const active = current !== null && range !== undefined && current >= range.start && current <= range.end;
    const number = document.createElement('div');
    if (!showAddresses) number.textContent = String(i + 1);
    else if (range) number.textContent = range.start === range.end ? String(range.start) : `${range.start}–${range.end}`;
    width = Math.max(width, number.textContent.length);
    number.className = active ? 'active' : '';
    gutter.append(number);
    const highlight = document.createElement('div');
    highlight.className = active ? 'active' : '';
    highlights.append(highlight);
  }
  editorStyle.setProperty('--gutter-width', `calc(${width}ch + 0.5rem)`);
  syncScroll();
}

for (const option of [lineNumbers, instructionNumbers]) {
  option.addEventListener('change', () => {
    updateLines();
    try {
      writeSetting(window.localStorage, gutterKey, instructionNumbers.checked ? 'instructions' : 'lines');
    } catch { /* Switching still works for this page. */ }
  });
}

function syncScroll() {
  gutter.style.transform = `translateY(${-editor.scrollTop}px)`;
  highlights.style.transform = `translateY(${-editor.scrollTop}px)`;
}

function render(message: string) {
  for (const name of ['s', 'a', 'b', 'c', 'd', 'e', 'f', 'sp'] as const) $(name).textContent = String(cpu[`register_${name}`]() >>> 0);
  $('pc').textContent = String(cpu.pc() >>> 0);
  inspector?.refresh();
  for (const refresh of refreshDevices) refresh();
  status.textContent = message;
  if (!$('asm-work').hidden) updateLines();
  ui?.trace();
  load.disabled = running;
  for (const id of ['tab-reference','tab-code']) ($(id) as HTMLButtonElement).disabled = running;
  for (const name of ['asm-run','reset']) ($(name) as HTMLButtonElement).disabled = running || (name === 'reset' && !snapshot);
  saveSlot.disabled = loadSlot.disabled = slotSelect.disabled = running;
  step.disabled = run.disabled = !ready || running || (cpu.pc() >>> 0) >= length;
  stop.disabled = !running;
  for (const id of ['step-line','step-into']) {
    const control = $(id) as HTMLButtonElement;
    control.hidden = !snapshot?.build;
    control.disabled = step.disabled || control.hidden;
  }
  ($('step-out') as HTMLButtonElement).disabled = step.disabled || !cpu.call_depth();
  editor.disabled = running;
}

function buildDevices() {
  silence();
  $('devices').classList.toggle('hw-widgets',!!board);
  refreshDevices = board?mountBoard($('devices'),cpu,board,()=>render(status.textContent),()=>running):mountDevices($('devices'),cpu,devices,()=>render(status.textContent));
}

function loadProgram(text = editor.value, build?: Build, autoRun = false, show = true, reset = false) {
  if (running) return;
  let started = false;
  try {
    const ranges: LineAddresses = [];
    const assembled = assemble(text, ranges);
    if (text === editor.value) lineAddresses = ranges;
    started = true;
    const { words } = assembled;
    loadImage(cpu,assembled,build);
    inspector?.load(assembled);
    devices = assembled.devices;
    buildDevices();
    length = words.length * 4;
    ready = true;
    loaded = true;
    snapshot = {text, build};
    ui?.snapshot(text, ranges, build, reset);
    if (show) $('tab-debugger').click();
    render(length ? `Loaded ${length/4} word(s).` : 'Program is empty.');
    if (autoRun && length) run.click();
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    $('asm-status').classList.toggle('error',true);
    $('asm-status').textContent = message;
    if (!started && snapshot) return;
    ready = false;
    loaded = false;
    inspector?.load();
    devices = [];
    refreshDevices=[];
    silence();
    $('devices').replaceChildren();
    render(error instanceof Error ? error.message : String(error));
  }
}

function executeOne() {
  const result = cpu.step();
  if (result > 1) ready = false;
  return instructionStatus(result,cpu,length,snapshot?.build);
}

let storage: ReturnType<typeof programStorage> | undefined;
try {
  storage = programStorage(window.localStorage);
  const draft = storage.draft();
  if (draft !== null) editor.value = draft;
} catch (_) { $('storage-status').textContent = 'Browser storage is unavailable.'; }
saveSlot.addEventListener('click', () => {
  try {
    if (!storage) throw new Error();
    const slot = Number(slotSelect.value);
    const old = storage.read(slot);
    if (old !== null && old !== editor.value && !confirm(`Overwrite program slot ${slot}?`)) return;
    storage.save(slot, editor.value);
    $('storage-status').textContent = `Saved to slot ${slot}.`;
  } catch (_) { $('storage-status').textContent = 'Could not save to browser storage.'; }
});
loadSlot.addEventListener('click', () => {
  try {
    if (!storage) throw new Error();
    const slot = Number(slotSelect.value), text = storage.read(slot);
    if (text === null) { $('storage-status').textContent = `Slot ${slot} is empty.`; return; }
    if (text !== editor.value && !confirm(`Replace the working program with slot ${slot}?`)) return;
    editor.value = text;
    editor.dispatchEvent(new Event('input'));
    $('storage-status').textContent = `Opened slot ${slot}. Load / reset to execute.`;
  } catch (_) { $('storage-status').textContent = 'Could not read browser storage.'; }
});
function bindTabs(selector: string, onSelect?: (tab: HTMLButtonElement) => void) {
  const tabs = [...document.querySelectorAll<HTMLButtonElement>(selector)];
  function select(tab: HTMLButtonElement) {
    if (tab.disabled) return;
    for (const item of tabs) {
      const selected = item === tab;
      item.setAttribute('aria-selected', String(selected));
      item.tabIndex = selected ? 0 : -1;
      const panel = item.getAttribute('aria-controls');
      if (!panel) throw new Error('Tab missing aria-controls');
      $(panel).hidden = !selected;
    }
    onSelect?.(tab);
  }
  for (const [index, tab] of tabs.entries()) {
    tab.addEventListener('click', () => select(tab));
    tab.addEventListener('keydown', event => {
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
      event.preventDefault();
      const next = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1
        : (index + (event.key === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length;
      select(tabs[next]);
      tabs[next].focus();
    });
  }
}
bindTabs('.reference-tabs [role="tab"]');
bindTabs('.pane-tabs [role="tab"]', tab => {
  ui?.workspaceChanged(tab.id);
  if (tab.id === 'tab-reference') updateLines();
  $('side-pane').scrollTop = 0;
  inspector?.refresh();
});
bindTabs('.viewer-tabs [role="tab"]', () => { inspector?.refresh(); ui?.trace(); });

load.addEventListener('click', () => loadProgram(editor.value,ui?.compiled()));
$('asm-run').addEventListener('click', () => loadProgram(editor.value,ui?.compiled(),true));
$('reset').addEventListener('click', () => {
  if (snapshot) loadProgram(snapshot.text,snapshot.build,false,true,true);
});
editor.addEventListener('input', () => {
  try { storage?.saveDraft(editor.value); $('storage-status').textContent = ''; } catch (_) { $('storage-status').textContent = 'Could not save draft in browser storage.'; }
  checkAssembly();
});
function checkAssembly() {
  lineAddresses = [];
  const info = $('asm-status');
  try {
    const draft = assemble(editor.value, lineAddresses);
    info.textContent = 'Assembled · ' + draft.words.length + ' words';
    info.classList.toggle('error',false);
  } catch (error) {
    info.textContent = error instanceof Error ? error.message : String(error);
    info.classList.toggle('error',true);
  }
  updateLines();
}
editor.addEventListener('scroll', syncScroll);
step.addEventListener('click', () => render(executeOne()));
stop.addEventListener('click', () => { running = false; render('Stopped.'); });
function execute(mode?: StepMode) {
  if (running || !ready) return;
  const session = ++runId;
  const arrived = mode && stepDestination(mode,cpu,snapshot?.build);
  let steps = 0;
  running = true;
  render('Running…');
  function batch() {
    if (!running || session !== runId) return;
    let message = '';
    const batchSize=board?Math.min(4096,Math.max(1,Math.floor(board.hz/60))):256;
    for (let i=0;i<batchSize;i++) {
      const pc = cpu.pc()>>>0;
      if (steps && ui?.breaks.has(pc)) { message = 'Breakpoint at ' + pc + '.'; break; }
      if (arrived && steps && (arrived(pc) || steps >= 10000)) {
        message = steps >= 10000 ? 'Paused after 10,000 instructions.' :
          mode === 'out' ? 'Returned to caller.' : 'Stepped one source line.';
        break;
      }
      message = executeOne();
      steps++;
      if (!ready || (cpu.pc()>>>0) >= length) break;
      if (i===batchSize-1) { render('Running…'); setTimeout(batch,board?1000*batchSize/board.hz:0); return; }
    }
    running = false;
    render(message);
  }
  setTimeout(batch,0);
}
run.addEventListener('click', () => execute());
$('step-line').addEventListener('click', () => execute('over'));
$('step-into').addEventListener('click', () => execute('into'));
$('step-out').addEventListener('click', () => execute('out'));

try {
  cpu = cpuExports(instance);
  hardware($('hardware'),demo=>{
    running=false;runId++;silence();refreshDevices=[];snapshot=undefined;ready=false;
    ui?.rebuild();
    if(demo)loadProgram(demo,undefined,true);
    else {
      const build=ui?.sourceBuild();
      if(!$('source-work').hidden && build?.assembly)loadProgram(build.assembly,build,false,false);
      else loadProgram(editor.value,undefined,false,false);
    }
  });
  inspector = createDebugger(cpu);
  if (document.getElementById('source')) {
    ui = studio(cpu,loadProgram,() => inspector?.refresh());
    $(ui.initial === 'tab-code' ? 'tab-code' : 'tab-reference').click();
  }
  const initial = ui?.initial === 'tab-code' ? ui.sourceBuild() : undefined;
  if (initial?.program) {
    checkAssembly();
    loadProgram(initial.assembly!,initial,false,false);
  } else {
    loadProgram(editor.value,undefined,false,false);
    if (snapshot) $('asm-status').textContent = 'Assembled · ' + length/4 + ' words';
  }
} catch (error) {
  status.textContent = `Could not load EmberCPU: ${error instanceof Error ? error.message : String(error)}. Build the WebAssembly file and serve this directory over HTTP.`;
  $('asm-status').textContent = $('compiler-status').textContent = status.textContent;
}
