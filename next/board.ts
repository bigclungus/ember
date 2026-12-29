import { BoardSession } from '../web/board-session.js';
import { expandDevices } from '../web/device-files.js';
import { createEngine, type BoardRun, type EngineRequest, type EngineResult, type OnInspector } from './engine.js';

// Interactive Run and Debug share the same board and debugger session.
export function createBoardEngine(callback: (result: EngineResult)=>void, inspect: OnInspector, onBoard: (active:boolean)=>void) {
  let session: BoardSession | undefined;
  let id: number | undefined;
  let pauseRequested = false;
  const engine = createEngine(callback, inspect, launch);

  function close() {
    id = undefined;
    if (session) {
      session.close();
      session = undefined;
      onBoard(false);
    }
  }

  function fail(reason: unknown) {
    const error = reason instanceof Error ? reason.message : String(reason);
    engine.control({action:'boardFrame',id,error});
    close();
  }

  function launch(run: BoardRun, request: EngineRequest) {
    if (run.id !== id) return;
    try {
      if (run.image) {
        const url = new URL('../board-worker.js', import.meta.url);
        url.search = new URL(import.meta.url).search;
        const {board,program,build} = run.image;
        const files = new Map(Object.entries(request.files).map(([path,source]) => ['/' + path,source]));
        for (const [path,source] of expandDevices(board, files.keys())) files.set(path,source);
        const current = new BoardSession(url,board,program,build,path=>files.get(path),frame => {
          if (session !== current) return;
          // The debugger only needs CPU-visible banks. Keep private VRAM
          // and display state out of the compiler worker.
          const banks = frame.banks.map((data, i) => board.banks?.[i].base === null ? new Uint32Array() : data);
          engine.control({action:'boardFrame',id,frame:{...frame,banks,devices:[],descriptions:[]}});
        },error=>{ if (session === current) fail(error); });
        session = current;
        onBoard(true);
      }
      if (!session) throw Error('Board disconnected. Stop and run again.');
      // The board sends its initial frame before executing any instruction.
      const action = request.action;
      if (action === 'debug') return;
      const mode = action === 'step' ? 'instruction'
        : action === 'into' || action === 'over' || action === 'out' ? action : undefined;
      session.resume(run.stops, action === 'run', mode);
      if (pauseRequested) session.pause();
    } catch (error) {
      if (run.id === id) fail(error);
    }
  }

  return {
    frame: () => session?.frame() ?? '',
    bank: (data: string) => session?.bank(data) ?? "[]",
    picture: (index: number) => session?.picture(index) ?? new Uint8Array(),
    input(data: string) {
      const [index,value] = JSON.parse(data);
      session?.input(index,value);
    },
    audio(enabled: boolean) { session?.audio(enabled); },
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
