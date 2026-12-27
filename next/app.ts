import {createDock} from './chat.js';
import {createEngine} from './engine.js';
import {load, save, openFolder, openZip, downloadZip} from './storage.js';

const pending: unknown[] = [];
const dock=createDock(message=>pending.push(message));
const engine = createEngine(result => pending.push({result}), event => pending.push(event));
const loading = document.querySelector<HTMLElement>('#loading')!;
const status = document.querySelector<HTMLElement>('#status')!;
const version = new URL(import.meta.url).search;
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

function failure(reason: string) {
  if (!loading.isConnected) document.body.append(loading);
  loading.classList.add('failed');
  status.textContent = reason;
}
window.addEventListener('error', e => {
  if (!ready || e.error instanceof WebAssembly.RuntimeError) failure('The editor stopped. Reload to retry or open Classic.');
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
    if (!state) return;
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
      case 'reset-chat':dock.reset();break;
      case 'chat':dock.toggle(data==='open');break;
      case 'select':dock.select(JSON.parse(data));break;
      case 'valid':return dock.valid(Number(data))?'yes':'no';
      case 'written':dock.result(JSON.parse(data));break;
      case 'references': return JSON.stringify(references);
      case 'theme':
        if (data) localStorage.setItem(themeKey, data);
        return localStorage.getItem(themeKey) ?? '';
      case 'load': { const state = load(); return state ? JSON.stringify(state) : ''; }
      case 'save':
        if (readFailure) return saveFailure = readFailure;
        const state=JSON.parse(data);
        dock.save(state);
        save(state);
        saveFailure = '';
        break;
      case 'next': return pending.length ? JSON.stringify(pending.shift()) : '';
      case 'send': engine.send(JSON.parse(data)); break;
      case 'read': engine.control({action:'read',...JSON.parse(data)}); break;
      case 'pause': engine.control({action:'pause'}); break;
      case 'speed': engine.control({action:'speed',speed:Number(data)}); break;
      case 'stop': engine.stop(); break;
      case 'folder': case 'zip': void pick(command === 'folder'); break;
      case 'download': downloadZip(JSON.parse(data)); break;
      case 'confirm': return confirm(data) ? 'yes' : 'no';
      case 'original': window.open(new URL('../classic/', import.meta.url), '_blank', 'noopener,noreferrer'); break;
      case 'ready':
        ready = true;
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
    if (command === 'theme') return '';
    return message(e);
  }
  return '';
}
Object.assign(globalThis,{EmberNext:{host}});

async function boot() {
  const std = fetch(new URL('../ide-stdlib.json'+version,import.meta.url)).then(r => r.json()).then(lib => {
    for (const file of lib.files) references['std://'+file.path] = file.source;
  }).catch(() => pending.push({error: 'The standard library reference could not be loaded.'}));
  const moduleURL = new URL('./ember_next.js'+version,import.meta.url);
  const binary = fetch(new URL('./ember_next_bg.wasm'+version,import.meta.url));
  const [{default: init},res] = await Promise.all([import(moduleURL.href),binary,std]);
  if (!res.ok) throw Error('Could not download Ember. HTTP '+res.status);
  status.textContent = 'Starting GPUI…';
  await init({module_or_path:res});
  setTimeout(() => {
    if (!ready) failure('Graphics startup timed out. Check that your browser supports WebGPU or WebGL2.');
  },30000);
}
// Existing shared links contain a secret in their fragment. Keep it in the
// fragment and switch to Classic before touching the local GPUI workspace.
function openClassicLink() {
  if (!/^#(?:share=[0-9a-f]{64}|local=[0-9a-f]{32})$/.test(location.hash)) return false;
  const url = new URL('../classic/', import.meta.url);
  url.search = location.search;
  url.hash = location.hash;
  location.replace(url);
  return true;
}
window.addEventListener('hashchange', openClassicLink);
if (!openClassicLink()) boot().catch(e => {console.error(e); failure('The editor could not start. '+message(e))});
