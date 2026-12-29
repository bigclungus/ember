// Browser IO for the shared Rust chat agent. Credentials stay out of workspace files, prompts and tool results.
import {endpoint, relay, searchDocs, type Attachment, type Relay} from '../web/ide-relay.js';

type Connect = {action: 'connect'; base: string; token: string} | {action: 'signin'};
type Command = Connect | {action: 'begin'} | {action: 'cancel'; id: number} | {action: 'disconnect'};
type Reply = {Connected: [{base: string; hosted: boolean}, string[]]} | {Failure: string};
interface Check {
  action: 'check';
  language: string;
  source: string;
  files: Attachment[];
  entry: string;
}
type IO = Check | {action: 'reference'; query: string; limit: number}
  | {action: 'responses'; body: object} | {action: 'line'};
interface Job {
  id: number;
  controller: AbortController;
  isTurn: boolean;
  reply?: Reply;
  stream?: RelayBody;
  reading?: boolean;
}

const hosted = new URL('../relay', import.meta.url).href;

async function signIn(signal: AbortSignal) {
  // Open synchronously while GPUI's button still has transient activation.
  const popup = window.open('about:blank', '_blank');
  if (!popup) throw Error('Allow the sign-in popup and try again.');
  popup.opener = null;
  try {
    const hex = (b: Uint8Array) => Array.from(b, n => n.toString(16).padStart(2, '0')).join('');
    const verifier = hex(crypto.getRandomValues(new Uint8Array(32)));
    const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier));
    signal.throwIfAborted();
    const challenge = hex(new Uint8Array(hash));
    const channel = new BroadcastChannel('ember-' + challenge);
    const deadline = AbortSignal.any([signal, AbortSignal.timeout(300_000)]);
    try {
      return await new Promise<string>((resolve, reject) => {
        deadline.onabort = () => reject(Error('Sign-in timed out. Try again.'));
        channel.onmessage = event => {
          if (typeof event.data === 'string' && /^[a-f0-9]{64}$/.test(event.data))
            resolve(verifier + '.' + event.data);
        };
        popup.location.replace('https://dashboard.clung.us/ember-connect?challenge=' + challenge);
      });
    } finally {
      deadline.onabort = null;
      channel.close();
    }
  } catch (error) {
    popup.close();
    throw error;
  }
}

function asset(file: string) {
  const url = new URL('../' + file, import.meta.url);
  url.search = new URL(import.meta.url).search;
  return url;
}

// The Responses endpoint can return either JSON or SSE. Count decoded HTTP
// bytes, including comments and line endings, before decoding UTF-8. Each new
// model turn starts a separate budget, as in the native relay.
class RelayBody {
  private reader: ReadableStreamDefaultReader<Uint8Array>;
  private decoder = new TextDecoder('utf-8', {fatal: true});
  private buffer = '';
  private bytes = 0;
  private done = false;

  constructor(response: Response, private signal: AbortSignal, private limit = 2_000_000) {
    signal.throwIfAborted();
    if (!response.body) throw Error('Missing RelayPool response.');
    this.reader = response.body.getReader();
    signal.addEventListener('abort', this.close, {once: true});
  }

  close = () => {
    if (this.done) return;
    this.done = true;
    this.signal.removeEventListener('abort', this.close);
    void this.reader.cancel().catch(() => {});
    this.reader.releaseLock();
  };

  private async read() {
    try {
      const {value, done} = await this.reader.read();
      this.signal.throwIfAborted();
      this.bytes += value?.byteLength ?? 0;
      if (this.bytes > this.limit) throw Error('RelayPool response too large.');
      this.buffer += this.decoder.decode(value, {stream: !done});
      if (done) this.close();
    } catch (error) {
      this.close();
      this.signal.throwIfAborted();
      throw error;
    }
  }

  async text() {
    while (!this.done) await this.read();
    this.signal.throwIfAborted();
    return this.buffer;
  }

  async line() {
    for (;;) {
      this.signal.throwIfAborted();
      const end = this.buffer.search(/[\r\n]/);
      if (end < 0 && !this.done) {
        await this.read();
        continue;
      }
      if (!this.buffer) return '';
      const line = end < 0 ? this.buffer : this.buffer.slice(0, end);
      this.buffer = end < 0 ? '' : this.buffer.slice(end + 1);
      if (line.startsWith('data:') && line.slice(5).trim()) return line;
    }
  }
}

let reference: string[] | undefined;
async function docs(signal: AbortSignal) {
  if (reference) return reference;
  const timeout = AbortSignal.any([signal, AbortSignal.timeout(15_000)]);
  const res = await fetch(asset('ide-reference.json'), {signal: timeout, redirect: 'error'});
  if (!res.ok) throw Error('Reference missing. Reload the IDE.');
  const parts = await res.json();
  timeout.throwIfAborted();
  return reference = parts as string[];
}

// The worker has no editor, network tools, board scripts or running CPU state.
async function check({language, source, entry, files}: Check, signal: AbortSignal) {
  if (!['ember', 'asm', 'build', 'run'].includes(language)) throw Error('Unknown check language.');
  if (new TextEncoder().encode(source).length > 50_000) throw Error('Scratch program too large');
  const project = language === 'build' || language === 'run';
  const selected = project && source ? source : entry;
  if (project && !files.some(f => f.path === selected)) throw Error('Entry is outside the workspace');
  // GPUI uses relative paths. Only the isolated compiler needs a slash.
  const input = {
    language, source, entry: selected ? '/' + selected : undefined,
    files: files.filter(f => project || f.path !== selected).map(f => ['/' + f.path, f.code]),
  };
  const worker = new Worker(asset('ide-check.js'), {type: 'module'});
  const timeout = AbortSignal.any([signal, AbortSignal.timeout(12_000)]);
  const result = await new Promise<string>((resolve, reject) => {
    timeout.onabort = () => reject(timeout.reason);
    worker.onmessage = ({data}) => {
      if (data === null) worker.postMessage(input);
      else resolve(data);
    };
    worker.onerror = () => reject(Error('Compiler worker unavailable'));
  }).finally(() => {
    timeout.onabort = null;
    worker.terminate();
  });
  // Match the success markers used by the shared GPUI tool status display.
  if (language === 'run' && /^Isolated CPU .*?· Program (halted|finished)\b/.test(result))
    return 'Finished ' + selected + '. ' + result;
  if (language === 'build' && /^(Compiled\.|Assembled )/.test(result))
    return 'Built ' + selected + '. ' + result;
  return result.replace(/^Compiled\. EmberASM excerpt\n/, 'Compiled\n');
}

export function createDock() {
  let serial = 0;
  let connection: Relay | undefined;
  let current: Job | undefined;

  async function connect(command: Connect, signal: AbortSignal): Promise<Reply> {
    const pocket = command.action === 'signin';
    const base = pocket ? hosted : endpoint(command.base);
    const token = pocket ? await signIn(signal) : command.token;
    signal.throwIfAborted();
    if (/[\u0000-\u001f\u007f]/.test(token)) throw Error('Invalid relay token.');
    const cfg = {base, token, model: 'auto', effort: ''};
    const timeout = AbortSignal.any([signal, AbortSignal.timeout(15_000)]);
    const body = new RelayBody(await relay(cfg, timeout), timeout);
    const {data} = JSON.parse(await body.text());
    timeout.throwIfAborted();
    if (!Array.isArray(data)) throw Error('Missing model list.');
    const models = data.map(item => item?.id)
      .filter(id => typeof id === 'string' && id.length && id.length <= 160 && !/[\u0000-\u001f\u007f]/.test(id))
      .slice(0, 500);
    connection = cfg;
    return {Connected: [{base, hosted: pocket}, models]};
  }

  function cancel() {
    current?.controller.abort();
    current = undefined;
  }

  function reset() {
    cancel();
    connection = undefined;
  }

  async function io(id: number, data: string): Promise<string> {
    const job = current;
    if (job?.id !== id || !job.isTurn) throw Error('Relay request stopped.');
    const signal = job.controller.signal;
    const request: IO = JSON.parse(data);
    if (request.action === 'check') return check(request, signal);
    if (request.action === 'reference') {
      const parts = await docs(signal);
      signal.throwIfAborted();
      return searchDocs(parts, request.query, request.limit);
    }
    if (job.reading) throw Error('Relay call already pending.');
    job.reading = true;
    try {
      if (request.action === 'line') {
        if (!job.stream) throw Error('No active relay stream.');
        return await job.stream.line();
      }
      if (request.action !== 'responses' || !request.body || typeof request.body !== 'object' ||
          Array.isArray(request.body)) throw Error('Invalid relay request.');
      if (!connection) throw Error('Connect to RelayPool first.');
      // Pi can finish a turn at response.completed, before [DONE] or EOF.
      job.stream?.close();
      job.stream = undefined;
      const timeout = AbortSignal.any([signal, AbortSignal.timeout(180_000)]);
      const response = await relay(connection, timeout, request.body);
      if (response.status === 400) {
        // Never propagate provider messages: they can quote source or credentials.
        let info;
        try {
          info = JSON.parse(await new RelayBody(response, timeout, 16_384).text())?.error;
        } catch {
          timeout.throwIfAborted(); // Hosted rejections have no body.
        }
        throw Object.assign(new Error('RelayPool HTTP 400'), {
          name: 'RelayBadRequest',
          param: typeof info?.param === 'string' ? info.param : undefined,
          code: typeof info?.code === 'string' ? info.code : undefined,
        });
      }
      const body = new RelayBody(response, timeout);
      if (response.headers.get('content-type')?.toLowerCase().includes('text/event-stream')) {
        job.stream = body;
        return 'sse';
      }
      return await body.text();
    } finally {
      job.reading = false;
    }
  }

  return {
    reset, io,
    request(command: Command): string {
      if (command.action === 'cancel') {
        if (current?.id === command.id) cancel();
        return '';
      }
      if (command.action === 'disconnect') {
        if (connection?.base === hosted) {
          void fetch(hosted + '/disconnect', {
            method: 'POST',
            headers: {Authorization: 'Bearer ' + connection.token},
            credentials: 'omit',
            redirect: 'error',
          }).catch(() => {});
        }
        reset();
        return '';
      }
      cancel();
      const job: Job = {id: ++serial, controller: new AbortController(), isTurn: command.action === 'begin'};
      current = job;
      if (command.action !== 'begin') {
        void connect(command, job.controller.signal).then(reply => { job.reply = reply; }, error => {
          const message = error?.name === 'TimeoutError' ? 'Relay request timed out.'
            : error instanceof SyntaxError ? 'Invalid relay response.'
            : error instanceof Error ? error.message : 'Relay request failed.';
          job.reply = {Failure: message};
        });
      }
      return String(job.id);
    },
    poll(id: number): string {
      if (current?.id !== id) return JSON.stringify({Failure: 'Relay request stopped.'});
      if (!current.reply) return '';
      const {reply} = current;
      current = undefined;
      return JSON.stringify(reply);
    },
  };
}
