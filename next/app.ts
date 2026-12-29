import {createHistoryStore} from './history-db.js';
import {createDock} from './chat.js';
import {createBoardEngine} from './board.js';
import {openHardware, closeHardware} from './hardware.js';
import {createShare} from './share.js';
import {load, loadLegacy, save, openFolder, openZip, downloadZip, listLocalWorkspaces, type Workspace} from './storage.js';

let draft: {source: Workspace; updated: Workspace; reveal?: string; run?: boolean} | undefined;
const pending: unknown[] = [];
const revisions = createHistoryStore(location.hash, historywarning => pending.push({historywarning}));
let archive = '';
const dock=createDock(message=>pending.push(message));
let current: Workspace;
let people: unknown;
const share = createShare({
  status: sharing => pending.push({sharing}),
  error: error => pending.push({error}),
  // Keep only the latest cursor event between UI ticks.
  peers: peers => { people = peers; },
});
const engine = createBoardEngine(result => pending.push({result}), event => pending.push(event));
const loading = document.querySelector<HTMLElement>('#loading')!;
const status = document.querySelector<HTMLElement>('#status')!;
const version = new URL(import.meta.url).search;
const activityBarKey = 'ember.ide.next.activityBar';
const themeKey = 'ember.ide.next.theme';
let references: Record<string, string> = {};
let ready = false;
let saveFailure = '';
let readFailure = '';
const message = (e: unknown) => e instanceof Error ? e.message : String(e);

// GPUI handles right clicks on its canvas. Keep native browser menus elsewhere.
document.addEventListener('contextmenu', event => {
  if (event.target instanceof HTMLCanvasElement) event.preventDefault();
}, {capture: true});

// GPUI's hidden textarea mirrors a short span around the caret. Undoing
// that span as a new edit can overwrite unrelated text after a cursor move.
// Route the intent to the focused GPUI field instead, including iOS gestures.
function inputHistory(event: Event) {
  if (!(event instanceof InputEvent) || event.isComposing || event.defaultPrevented) return;
  if (event.inputType !== 'historyUndo' && event.inputType !== 'historyRedo') return;
  const target = event.target;
  if (!(target instanceof HTMLTextAreaElement) || target.parentElement !== document.body ||
      target.style.opacity !== '0') return;
  // Some keyboards only deliver input, or a non-cancelable beforeinput.
  // In the latter case wait for input so each intent is handled exactly once.
  if (event.type === 'beforeinput' && !event.cancelable) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  pending.push({edithistory:event.inputType === 'historyRedo'});
}
document.addEventListener('beforeinput', inputHistory, true);
document.addEventListener('input', inputHistory, true);

function failure(reason: string) {
  if (!loading.isConnected) document.body.append(loading);
  loading.classList.add('failed');
  status.textContent = reason;
}
window.addEventListener('error', e => {
  if (!ready || e.error instanceof WebAssembly.RuntimeError) failure('The editor stopped. Reload to retry.');
});
window.addEventListener('unhandledrejection', e => {
  if (!ready || e.reason instanceof WebAssembly.RuntimeError) failure('Could not start the graphics backend. Check WebGPU or WebGL2 availability.');
});
window.addEventListener('beforeunload', e => {
  if (saveFailure) { e.preventDefault(); e.returnValue = true; }
});

async function pick(folder: boolean) {
  try {
    const state = await (folder ? openFolder() : openZip());
    if (!state || share.active) return;
    const info = folder ? 'This is a snapshot. Edits stay in this browser and do not write back to your folder.' : 'Edits stay in this browser.';
    if (confirm(`Import ${Object.keys(state.files).length} files and replace this workspace? ${info} Download a ZIP first to keep a copy.`))
      pending.push({import: state});
  } catch (e) {
    if (!(e instanceof DOMException && e.name === 'AbortError')) pending.push({error: message(e)});
  }
}

// The single-threaded GPUI event loop drains messages on the UI thread.
// Never re-enter Rust synchronously from a storage or worker callback.
function host(command: string, data: string): string {
  try {
    switch (command) {
      case 'reset-chat':
        draft = undefined;
        closeHardware();
        engine.stop();
        dock.reset();
        break;
      case 'chat':dock.toggle(data==='open');break;
      case 'select': {
        const selection = JSON.parse(data);
        dock.select(selection);
        share.select(selection);
        break;
      }
      case 'valid':return dock.valid(Number(data))?'yes':'no';
      case 'written':dock.result(JSON.parse(data));break;
      case 'references': return JSON.stringify(references);
      case 'activity-bar':
        if (data) localStorage.setItem(activityBarKey, data);
        return localStorage.getItem(activityBarKey) ?? '';
      case 'theme':
        if (data) localStorage.setItem(themeKey, data);
        return localStorage.getItem(themeKey) ?? '';
      case 'load': { const state = load(); return state ? JSON.stringify(state) : ''; }
      case 'history-load': {
        const saved = archive;
        archive = '';
        return readFailure ? '' : saved;
      }
      case 'history-write': if (!saveFailure && !readFailure) void revisions.write(data); break;
      case 'history-reset': if (!saveFailure && !readFailure) void revisions.reset(); break;
      case 'save':
        if (readFailure) return saveFailure = readFailure;
        const state=JSON.parse(data);
        dock.save(state);
        current=state;
        if (!share.save(state)) save(state);
        saveFailure = '';
        break;
      case 'next': {
        const shared=share.poll();
        if (shared) return JSON.stringify({shared});
        if (pending.length) return JSON.stringify(pending.shift());
        if (draft) {
          // Remote updates take priority. Never replace another editor's
          // changes with a stale snapshot from the board configurator.
          const {source, updated, reveal, run} = draft;
          draft = undefined;
          if (JSON.stringify(source.files) !== JSON.stringify(current.files) ||
              JSON.stringify(source.dirs) !== JSON.stringify(current.dirs) ||
              source.entry !== current.entry)
            return JSON.stringify({error:'Workspace changed. Reopen Hardware to edit the latest version.'});
          if (reveal) pending.push({reveal});
          if (run) pending.push({run:true});
          return JSON.stringify({shared:updated});
        }
        if (people) {
          const peers = people;
          people = undefined;
          return JSON.stringify({peers});
        }
        return '';
      }
      case 'send': engine.send(JSON.parse(data)); break;
      case 'read': engine.control({action:'read',...JSON.parse(data)}); break;
      case 'pause': engine.control({action:'pause'}); break;
      case 'speed': engine.control({action:'speed',speed:Number(data)}); break;
      case 'stop': engine.stop(); break;
      case 'folder': case 'zip': void pick(command === 'folder'); break;
      case 'download': downloadZip(JSON.parse(data)); break;
      case 'confirm': return confirm(data) ? 'yes' : 'no';
      case 'hardware': {
        const source = current;
        void openHardware(source, (updated, reveal, run) => {
          draft = {source, updated, reveal, run};
        }, error => pending.push({error}));
        break;
      }
      case 'board': return engine.showBoard() ? '' : 'Run a workspace with board.toml to see its devices.';
      case 'guest':return location.hash.startsWith('#share=') ? 'yes' : 'no';
      case 'touch':return navigator.maxTouchPoints > 0 ? 'yes' : 'no';
      case 'sharing':return share.active ? 'yes' : 'no';
      case 'share':share.toggle(current);break;
      case 'undo': case 'redo':return share.history(data,command==='redo')?'yes':'no';
      case 'locals':return JSON.stringify(listLocalWorkspaces().filter(w=>w.hash!==location.hash).map(w=>[w.hash,w.name]));
      case 'local':if (!share.active) location.hash=data;break;
      case 'recover': {
        if (share.active) return 'Leave this session to recover a local workspace.';
        const restore=loadLegacy();
        if (!restore) return 'No earlier browser workspace was found on this device.';
        if (confirm('Replace this workspace with the earlier saved version? Download a ZIP first to keep your current files.'))
          pending.push({restore});
        break;
      }
      case 'ready':
        ready = true;
        share.join();
        requestAnimationFrame(() => { if (!loading.classList.contains('failed')) loading.remove(); });
        break;
    }
  } catch (e) {
    if (command === 'load') {
      readFailure = 'Cannot open browser storage. Export a ZIP to keep edits. ' + message(e);
      pending.push({error: readFailure});
      return '';
    }
    if (command === 'save') return saveFailure = 'Not saved. Download a ZIP to keep edits. ' + message(e);
    if (command === 'theme' || command === 'activity-bar') return '';
    return message(e);
  }
  return '';
}
// GPUI Web 0.3 diffs the mirror against the previous value before replacing
// the entire selection. A shared prefix gets stripped twice. Keep ordinary
// typing and composition native, handling only the ambiguous replacement.
function bind_editor(replace: (selected: string, text: string) => boolean, flush: () => void) {
  document.addEventListener('beforeinput', event => {
    if (!event.cancelable || event.defaultPrevented || event.isComposing ||
        event.inputType !== 'insertText' || !event.data) return;
    const field = event.target;
    if (!(field instanceof HTMLTextAreaElement) || field.parentElement !== document.body ||
        field.style.opacity !== '0' || field.selectionStart === field.selectionEnd) return;
    const selected = field.value.slice(field.selectionStart, field.selectionEnd);
    if (selected[0] === event.data[0] && replace(selected, event.data)) {
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  }, true);
  document.addEventListener('visibilitychange', () => { if (document.hidden) flush(); });
  window.addEventListener('pagehide', flush);
}
Object.assign(globalThis,{EmberNext:{host, bind_editor}});

async function boot() {
  const historyReady = revisions.load().then(value => { archive = value; });
  const std = fetch(new URL('../ide-stdlib.json'+version,import.meta.url)).then(r => r.json()).then(lib => {
    for (const file of lib.files) references['std://'+file.path] = file.source;
  }).catch(() => pending.push({error: 'The standard library reference could not be loaded.'}));
  const moduleURL = new URL('./ember_next.js'+version,import.meta.url);
  const binary = fetch(new URL('./ember_next_bg.wasm'+version,import.meta.url));
  const [{default: init},res] = await Promise.all([import(moduleURL.href),binary,std,historyReady]);
  if (!res.ok) throw Error('Could not download Ember. HTTP '+res.status);
  status.textContent = 'Starting GPUI…';
  await init({module_or_path:res});
  setTimeout(() => {
    if (!ready) failure('Graphics startup timed out. Check that your browser supports WebGPU or WebGL2.');
  },30000);
}

// Invitations and local forks stay in the URL fragment. A new document
// binds its own storage slot before loading any files.
window.addEventListener('hashchange', () => location.reload());
boot().catch(e => {console.error(e); failure('The editor could not start. '+message(e))});
