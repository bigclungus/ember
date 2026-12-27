import type { Program } from '../web/assembler.js';
import type { Board } from '../web/board.js';
import type { BoardDebug } from '../web/board-session.js';

export interface BoardRun {
  id: number;
  stops: number[];
  image?: {board: Board; program: Program; build?: BoardDebug};
}

export interface EngineRequest {
  id: number;
  action: 'check' | 'build' | 'run' | 'test' | 'debug' | 'step' | 'continue' | 'into' | 'over' | 'out';
  speed?: number;
  interactive?: boolean;
  breakpoints?: {path: string; line: number}[];
  files: Record<string, string>;
  entry: string;
}

export interface Location {
  path: string;
  line: number;
  col: number;
}

export interface Variable {
  name: string;
  ty: string;
  value: string;
  address: number;
  bytes: number;
  children?: Variable[];
}

export interface EngineResult {
  id: number;
  ok: boolean;
  output: string;
  assembly?: string;
  diagnostics?: (Location & { message: string })[];
  definitions?: Record<string, Location>;
  package_aliases?: { files: string[]; redirects: Record<string, string> }[];
  registers?: Record<string, number>;
  paused?: boolean;
  yielded?: boolean;
  location?: Location;
  asm_line?: number;
  instructions?: number;
  cycles?: number;
  top?: number;
  stack_bottom?: number;
  labels?: Record<string, number>;
  stack?: {name: string; location?: Location; locals: Variable[]}[];
  statics?: Variable[];
}

type InspectorEvent =
  | {page:{id:number; base:number; bytes:number[]}}
  | {progress:EngineResult};
type OnBoard = (run:BoardRun, pending:EngineRequest)=>void;
export type OnInspector = (event:InspectorEvent)=>void;

// GPUI stays responsive while WASM compiles, fetches dependencies, or runs
// a program. Keep the worker warm between requests, but never queue stale work
// behind a running program or a previous top-level build.
export function createEngine(callback: (reply: EngineResult) => void, inspect: OnInspector, onBoard?: OnBoard) {
  // Keep background diagnostics and test discovery off the paused CPU's
  // worker. Superseding a check must never terminate a debug session.
  let latest: number | undefined;
  const deliver = (result: EngineResult) => {
    if (latest === result.id) callback(result);
  };
  const checks = channel(deliver), execution = channel(deliver,inspect,onBoard);
  return {
    control: execution.control,
    send(request: EngineRequest) {
      latest = request.id;
      if (['check', 'build', 'test'].includes(request.action)) checks.send(request);
      else execution.send({...request, interactive: !!onBoard});
    },
    stop() { latest = undefined; checks.stop(); execution.stop(); },
  };
}

function channel(callback: (reply: EngineResult) => void, inspect?: OnInspector, onBoard?: OnBoard) {
  let worker: Worker | undefined;
  let pending: EngineRequest | undefined;
  let ready = false;

  function stop() {
    worker?.terminate();
    worker = undefined;
    pending = undefined;
    ready = false;
  }
  function send(request: EngineRequest) {
    if (pending && ready && !['step', 'continue', 'into', 'over', 'out'].includes(request.action)) stop();
    pending = request;
    try {
      if (!worker) {
        const url = new URL('./worker.js', import.meta.url);
        url.search = new URL(import.meta.url).search;
        const current = new Worker(url, { type: 'module', name: 'Ember toolchain' });
        worker = current;
        current.onmessage = ({data}: MessageEvent<EngineResult | InspectorEvent | {board:BoardRun} | null>) => {
          if (worker !== current) return;
          if (data && ('page' in data || 'progress' in data)) {inspect?.(data);return;}
          if (!pending) return;
          if (data && 'board' in data) {
            if (pending.id === data.board.id) onBoard?.(data.board, pending);
            return;
          }
          // toolchain.ts instantiates WASM asynchronously before registering onmessage.
          if (data === null) {
            ready = true;
            current.postMessage(pending);
          } else if (pending.id === data.id) {
            pending = undefined;
            callback(data);
          }
        };
        current.onerror = event => {
          if (worker !== current) return;
          const id = pending?.id;
          stop();
          if (id !== undefined) callback({id, ok: false, output: event.message || 'Could not load the Ember toolchain.'});
        };
      } else if (ready) worker.postMessage(request);
    } catch (error) {
      stop();
      callback({id: request.id, ok: false, output: String(error)});
    }
  }
  return { send, stop, control: (data:unknown) => worker?.postMessage(data) };
}
