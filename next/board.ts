import type { BoardSession } from '../web/board-session.js';
import { createEngine, type BoardRun, type EngineRequest, type EngineResult, type OnInspector } from './engine.js';

// GPUI reserves a rectangle in the active Board tab. Keep the device DOM
// alive when the tab is hidden so workers, canvases and controls retain state.
function panel() {
  const root = document.createElement('div');
  root.id = 'board-run';
  root.hidden = true;
  root.setAttribute('role', 'tabpanel');
  root.setAttribute('aria-label', 'Board');
  const devices = document.createElement('div');
  devices.id = 'devices';
  devices.className = 'hw-widgets';
  root.append(devices);
  for (const type of ['keydown','keyup','keypress']) root.addEventListener(type, e => e.stopPropagation());
  document.body.append(root);
  let bounds = '';
  return {
    layout(next: string) {
      if (bounds === next) return;
      bounds = next;
      if (!next) {
        root.hidden = true;
        return;
      }
      const [x, y, width, height] = JSON.parse(next) as number[];
      Object.assign(root.style, {left:x+'px', top:y+'px', width:width+'px', height:height+'px'});
      root.hidden = width <= 0 || height <= 0;
    },
    close: () => root.remove(),
  };
}

// Only the interactive Run and Debug actions use this adapter. The simulator
// and renderer stay in their own workers, with the original source prompt.
export function createBoardEngine(callback: (result: EngineResult)=>void, inspect: OnInspector, onBoard: (active:boolean)=>void) {
  let session: BoardSession | undefined;
  let view: ReturnType<typeof panel> | undefined;
  let id: number | undefined;
  let pauseRequested = false;
  const engine = createEngine(callback, inspect, launch);

  function close() {
    id = undefined;
    session?.close();
    session = undefined;
    if (view) {
      view.close();
      view = undefined;
      onBoard(false);
    }
  }

  function fail(reason: unknown) {
    const error = reason instanceof Error ? reason.message : String(reason);
    engine.control({action:'boardFrame',id,error});
    close();
  }

  async function launch(run: BoardRun, request: EngineRequest) {
    try {
      if (run.image) {
        // Resolve from the web root so BoardSession's nested workers, WASM
        // and TypeScript compiler all use their existing versioned imports.
        const asset = (name:string) => new URL('../' + name + new URL(import.meta.url).search, import.meta.url).href;
        const {BoardSession}: typeof import('../web/board-session.js') = await import(asset('board-session.js'));
        const {board,program,build} = run.image;
        const files = new Map(Object.entries(request.files).map(([path,source]) => ['/' + path,source]));
        if (board.parts.length || board.nodes?.some(node => node.source === 'Text720')) {
          const {expandDevices}: typeof import('../web/device-files.js') = await import(asset('device-files.js'));
          for (const [path,source] of expandDevices(board, files.keys())) files.set(path,source);
        }
        if (run.id !== id) return;
        view = panel();
        const current = new BoardSession(board,program,build,path=>files.get(path),frame => {
          if (session !== current) return;
          if (frame.reason) current.paused();
          // The debugger only needs CPU-visible banks. Keep private VRAM
          // and display state in the device panel instead of cloning them.
          const banks = frame.banks.map((data, i) => board.banks?.[i].base === null ? new Uint32Array() : data);
          engine.control({action:'boardFrame',id,frame:{...frame,banks,devices:[],descriptions:[]}});
        },error=>{ if (session === current) fail(error); });
        session = current;
        onBoard(true);
      }
      if (run.id !== id) return;
      if (!session) throw Error('Board disconnected. Stop and run again.');
      // The board sends its initial frame before executing any instruction.
      const action = request.action;
      if (action === 'debug') return;
      const mode = action === 'step' ? 'instruction'
        : action === 'into' || action === 'over' || action === 'out' ? action : undefined;
      session.resume(new Set(run.stops), action === 'run', mode);
      if (pauseRequested) session.pause();
    } catch (error) {
      if (run.id === id) fail(error);
    }
  }

  return {
    layout(bounds: string) { view?.layout(bounds); },
    send(request: EngineRequest) {
      if (request.action === 'run' || request.action === 'debug') close();
      if (!['check','build','test'].includes(request.action)) {
        id = request.id;
        pauseRequested = false;
      }
      engine.send(request);
    },
    control(data: {action:string; [key:string]:unknown}) {
      if (data.action === 'pause') {
        pauseRequested = true;
        if (session) return session.pause();
      }
      engine.control(data);
    },
    stop() { close(); engine.stop(); },
  };
}
