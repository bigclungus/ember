// Transport only. GPUI owns both the conversation and the editor. The relay
// token stays in this window and never enters a workspace save or chat event.
import {
  endpoint, relay, runChat, readScope, replacement, searchDocs, tools,
  type Attachment, type Call, type Message, type Relay,
} from '../web/ide-relay.js';

interface Ask {
  action: 'ask';
  agent: boolean;
  model: string;
  effort: string;
  system: string;
  user: string;
  question: string;
  history: [string, string][];
  entry: string;
  files: Attachment[];
}
type Request = Ask | {action: 'connect'; base: string; token: string} | {action: 'signin'};
type Command = Request | {action: 'cancel'; id: number} | {action: 'disconnect'};
// Mirrors chat/context.rs. Never forward raw provider events to the panel.
type Reply =
  | 'Turn'
  | {Connected: [{base: string; hosted: boolean}, string[]]}
  | {Progress: string}
  | {Summary: string}
  | {Text: string}
  | {ToolStart: string}
  | {ToolEnd: [string, boolean]}
  | {Answer: [string, string]}
  | {Failure: string};

interface Edit {
  path: string;
  original: string | null;
  changed: string;
  start: number;
  end: number;
  after: string;
}
type Write = (edit: Edit, signal: AbortSignal) => Promise<void>;
type Emit = (event: Reply) => void;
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

let reference: string[] | undefined;
async function docs(signal: AbortSignal) {
  if (reference) return reference;
  const res = await fetch(asset('ide-reference.json'), {
    signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
  });
  if (!res.ok) throw Error('Reference missing. Reload the IDE.');
  return reference = await res.json() as string[];
}

// The worker has no editor, network tools, board scripts or running CPU state.
function check(request: Ask, language: string, source: string, signal: AbortSignal) {
  if (!['ember', 'asm', 'build', 'run'].includes(language)) throw Error('Unknown check language.');
  if (source.length > 50_000) throw Error('Scratch program too large');
  const project = language === 'build' || language === 'run';
  const selected = project && source ? source.replace(/^\//, '') : request.entry;
  const files = request.files.filter(file => project || file.path !== selected)
    .map(file => ['/' + file.path, file.code]);
  const entry = selected ? '/' + selected : undefined;
  const worker = new Worker(asset('ide-check.js'), {type: 'module'});
  return new Promise<string>(resolve => {
    const done = (text: string) => {
      clearTimeout(timeout);
      signal.removeEventListener('abort', abort);
      worker.terminate();
      resolve(text);
    };
    const abort = () => done('Canceled');
    const timeout = setTimeout(() => done('Check timed out'), 12_000);
    signal.addEventListener('abort', abort, {once: true});
    worker.onmessage = e => {
      if (e.data === null) worker.postMessage({source, language, files, entry});
      else done(e.data);
    };
    worker.onerror = () => done('Compiler worker unavailable');
  });
}

async function tool(request: Ask, call: Call, signal: AbortSignal, emit: Emit, write: Write) {
  const {name, arguments: raw} = call.function;
  const spec = tools.find(t => t.function.name === name);
  let args: Record<string, string>;
  try {
    args = JSON.parse(raw);
    if (!spec || spec.function.parameters.required.some(key => typeof args[key] !== 'string'))
      throw Error();
  } catch {
    emit({ToolStart: 'Workspace tool'});
    emit({ToolEnd: ['Failed', false]});
    return 'Unsupported tool or arguments.';
  }
  // The browser compiler uses leading slashes. GPUI stores relative paths.
  const path = name === 'read' || name === 'propose' ? args.path.replace(/^\//, '') : '';
  const file = request.files.find(f => f.path === path);
  const leaf = file?.path.split('/').pop()?.slice(0, 80) || 'file';
  const label = name === 'read' ? path ? 'Read ' + leaf : 'List workspace files'
    : name === 'propose' ? 'Write ' + leaf
    : name === 'check' ? args.language === 'run' ? 'Run on isolated CPU'
        : args.language === 'build' ? 'Build workspace' : 'Check program'
    : name === 'reference' ? 'Search Ember reference' : 'Search workspace';
  emit({ToolStart: label});
  try {
    let result: string, outcome: string, ok = true;
    switch (name) {
      case 'read':
      case 'search': {
        result = readScope(request.files, name, {...args, path});
        const lines = result.split('\n').length;
        outcome = result.startsWith('No matching code') || result === 'No more files.'
          ? 'No matches' : lines + (lines === 1 ? ' line' : ' lines');
        break;
      }
      case 'reference':
        result = searchDocs(await docs(signal), args.query, 4500) || 'No matches';
        outcome = result === 'No matches' ? result : 'Found references';
        break;
      case 'check':
        result = await check(request, args.language, args.source, signal);
        ok = /^(Compiled\.|Assembled |Isolated CPU .*?· Program (halted|finished))/.test(result);
        outcome = ok ? 'Passed' : 'Check failed';
        break;
      case 'propose': {
        const {before, after} = args;
        if (!path || path.startsWith('/') || (!file && (before || !after)))
          throw Error('Choose an editable file or use an empty before for a new file.');
        const original = file?.code ?? null;
        const start = file ? replacement(file, before, after).offset : 0;
        const end = start + before.length;
        const changed = original === null ? after : original.slice(0, start) + after + original.slice(end);
        // The UI thread rejects stale files. Do not update the tool snapshot
        // or report success to the model before the editor confirms the write.
        await write({path, original, changed, start, end, after}, signal);
        signal.throwIfAborted();
        if (file) file.code = changed;
        else request.files.push({path, code: changed, editable: true, line: 1});
        if (!request.entry && /\.(mbr|ember|asm|s|emberasm)$/i.test(path)) request.entry = path;
        result = (file ? 'Edited ' : 'Created ') + path + ' in the editor.';
        outcome = 'Applied';
        break;
      }
      default: throw Error('Unknown workspace tool.');
    }
    signal.throwIfAborted();
    emit({ToolEnd: [outcome, ok]});
    return result;
  } catch (error) {
    signal.throwIfAborted();
    emit({ToolEnd: ['Failed', false]});
    return String(error);
  }
}

async function ask(request: Ask, connection: Relay, signal: AbortSignal, emit: Emit, write: Write) {
  const cfg = {...connection, model: request.model, effort: request.effort};
  let system = request.system;
  if (!request.agent) {
    const manual = await docs(signal);
    system += '\n' + (searchDocs(manual, request.question, 7000) ||
      searchDocs(manual, 'Ember functions', 4000));
  }
  const messages: Message[] = [{role: 'system', content: system}];
  for (const [question, answer] of request.history)
    messages.push({role: 'user', content: question}, {role: 'assistant', content: answer});
  messages.push({role: 'user', content: request.user});
  const answer = await runChat(cfg, signal, messages, request.agent, {
    start() { emit('Turn'); emit({Progress: 'Waiting for RelayPool…'}); },
    text(chunk) { emit({Text: chunk}); },
    summary(chunk) { emit({Summary: chunk}); },
    message() {}, // render deltas, then the final response once
    tool(call) { return tool(request, call, signal, emit, write); },
  });
  emit({Answer: [request.question, answer]});
}

export function createDock(enqueue: (message: {edit: Edit & {id: number}}) => void) {
  let serial = 0;
  let connection: Relay | undefined;
  let current: {id: number; controller: AbortController; replies: Reply[]} | undefined;
  const edits = new Map<number, (error: string) => void>();
  const write: Write = (edit, signal) => new Promise<void>((resolve, reject) => {
    signal.throwIfAborted();
    const id = ++serial;
    const cancel = () => {
      edits.delete(id);
      reject(Error('Stopped'));
    };
    signal.addEventListener('abort', cancel, {once: true});
    edits.set(id, error => {
      signal.removeEventListener('abort', cancel);
      if (error) reject(Error(error)); else resolve();
    });
    enqueue({edit: {...edit, id}});
  });

  async function start(command: Request, signal: AbortSignal, emit: Emit) {
    if (command.action === 'ask') {
      if (!connection) throw Error('Connect to RelayPool first.');
      return ask(command, connection, signal, emit, write);
    }
    const pocket = command.action === 'signin';
    const base = pocket ? hosted : endpoint(command.base);
    const token = pocket ? await signIn(signal) : command.token;
    signal.throwIfAborted();
    if (/[\u0000-\u001f\u007f]/.test(token)) throw Error('Invalid relay token.');
    const cfg = {base, token, model: 'auto', effort: ''};
    const timeout = AbortSignal.any([signal, AbortSignal.timeout(15_000)]);
    const {data} = await (await relay(cfg, timeout)).json();
    timeout.throwIfAborted();
    if (!Array.isArray(data)) throw Error('Missing model list.');
    const models = data.map(item => item?.id)
      .filter(id => typeof id === 'string' && id.length && id.length <= 160 && !/[\u0000-\u001f\u007f]/.test(id))
      .slice(0, 500);
    connection = cfg;
    emit({Connected: [{base, hosted: pocket}, models]});
  }

  function cancel() {
    current?.controller.abort();
    current = undefined;
  }

  function reset() {
    cancel();
    connection = undefined;
  }

  return {
    reset,
    valid(id: number) { return edits.has(id); },
    result({id, error}: {id: number; error: string}) {
      edits.get(id)?.(error);
      edits.delete(id);
    },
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
      const id = ++serial;
      const controller = new AbortController();
      const replies: Reply[] = [];
      current = {id, controller, replies};
      const emit: Emit = event => {
        if (current?.id !== id) return;
        // Batch adjacent deltas for one GPUI frame without crossing a turn,
        // summary or tool boundary.
        const prev = replies.at(-1);
        if (event !== 'Turn' && prev && prev !== 'Turn') {
          if ('Text' in event && 'Text' in prev) { prev.Text += event.Text; return; }
          if ('Summary' in event && 'Summary' in prev) { prev.Summary += event.Summary; return; }
        }
        replies.push(event);
      };
      void start(command, controller.signal, emit).catch(error => {
        if (controller.signal.aborted) return;
        const message = error?.name === 'TimeoutError' ? 'Relay request timed out.'
          : error instanceof SyntaxError ? 'Invalid relay response.'
          : error instanceof Error ? error.message : 'Relay request failed.';
        emit({Failure: message});
      });
      return String(id);
    },
    poll(id: number): string {
      if (current?.id !== id) return JSON.stringify({Failure: 'Relay request stopped.'});
      const reply = current.replies.shift();
      if (!reply) return '';
      if (reply !== 'Turn' && ('Connected' in reply || 'Failure' in reply || 'Answer' in reply))
        current = undefined;
      return JSON.stringify(reply);
    },
  };
}
