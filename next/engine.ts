export interface EngineRequest {
  id: number;
  action: 'check' | 'build' | 'run' | 'test' | 'debug' | 'step' | 'continue';
  breakpoints?: {path: string; line: number}[];
  files: Record<string, string>;
  entry: string;
}

export interface Location {
  path: string;
  line: number;
  col: number;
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
  location?: Location;
  asm_line?: number;
  instructions?: number;
}

// GPUI stays responsive while WASM compiles, fetches dependencies, or runs
// a program. Keep the worker warm between requests, but never queue stale work
// behind a running program or a previous top-level build.
export function createEngine(callback: (reply: EngineResult) => void) {
  // Keep background diagnostics and test discovery off the paused CPU's
  // worker. Superseding a check must never terminate a debug session.
  let latest: number | undefined;
  const deliver = (result: EngineResult) => {
    if (latest === result.id) callback(result);
  };
  const checks = channel(deliver), execution = channel(deliver);
  return {
    send(request: EngineRequest) {
      latest = request.id;
      if (['check', 'build', 'test'].includes(request.action)) checks.send(request);
      else execution.send(request);
    },
    stop() { latest = undefined; checks.stop(); execution.stop(); },
  };
}

function channel(callback: (reply: EngineResult) => void) {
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
    if (pending && ready && request.action !== 'step' && request.action !== 'continue') stop();
    pending = request;
    try {
      if (!worker) {
        const url = new URL('./worker.js', import.meta.url);
        url.search = new URL(import.meta.url).search;
        const current = new Worker(url, { type: 'module', name: 'Ember toolchain' });
        worker = current;
        current.onmessage = ({data}: MessageEvent<EngineResult | null>) => {
          if (worker !== current || !pending) return;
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
  return { send, stop };
}
