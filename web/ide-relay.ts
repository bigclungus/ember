// Preserve the exact ID advertised by the relay, including a provider prefix.
export function sol62(id: string) {
  return /^(?:[\w.+-]+[/:])*sol[ _-]?6[._-]2$/i.test(id);
}
export function chatDefaults(ids: string[]) {
  const model = ids.find(id => id.toLowerCase() === 'sol-6.2') ?? ids.find(sol62);
  return model ? { model, effort: 'medium' } : { model: 'auto', effort: '' };
}

export interface Relay {
  base: string;
  token: string;
  model: string;
  effort: string;
}
export type Call = { id: string; type: 'function'; function: { name: string; arguments: string } };
export type Message = {
  role: 'system' | 'user' | 'assistant' | 'tool';
  content: string;
  tool_calls?: Call[];
  tool_call_id?: string;
};
export function endpoint(raw: string) {
  const url = new URL(raw.trim());
  if (
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    (url.protocol !== 'https:' &&
      !(url.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)))
  )
    throw Error(
      'Use an HTTPS RelayPool base URL or local loopback, without credentials or query parameters.',
    );
  return url.origin + (url.pathname.replace(/\/+$/, '') || '/v1');
}
export async function relay(cfg: Relay, signal: AbortSignal, body?: object) {
  let res: Response;
  const url = endpoint(cfg.base) + (body ? '/chat/completions' : '/models');
  try {
    res = await fetch(url, {
      signal,
      method: body ? 'POST' : 'GET',
      credentials: 'omit',
      redirect: 'error',
      referrerPolicy: 'no-referrer',
      cache: 'no-store',
      headers: {
        ...(cfg.token ? { Authorization: 'Bearer ' + cfg.token } : {}),
        ...(body ? { 'Content-Type': 'application/json' } : {}),
      },
      body: body ? JSON.stringify(body) : undefined,
    });
  } catch (e) {
    if (signal.aborted) throw e;
    throw Error('Cannot reach RelayPool. Check the URL and browser access (CORS).');
  }
  if (!res.ok)
    throw Error(
      'RelayPool HTTP ' +
        res.status +
        ' · ' +
        ([401, 403].includes(res.status)
          ? 'Check the token and access.'
          : res.status === 429
            ? 'Busy or rate limited. Retry later.'
            : 'Check model, context size, effort and support for tools.'),
    );
  return res;
}
export async function completion(
  res: Response,
  emit: (text: string) => void,
  summary?: (text: string) => void,
): Promise<Message> {
  const calls: Call[] = [];
  let text = '',
    ended = false,
    finish = '';
  function accept(chunk: any) {
    if (chunk.error) throw Error('RelayPool reported a generation error.');
    const choice = chunk.choices?.[0];
    if (!choice) return;
    const msg = choice.delta ?? choice.message;
    if (choice.finish_reason) {
      ended = true;
      finish = choice.finish_reason;
    }
    // Only display fields explicitly marked as provider summaries. Do not
    // render or replay raw reasoning, reasoning_content or encrypted items.
    if (typeof msg?.reasoning_summary === 'string') summary?.(msg.reasoning_summary);
    else if (Array.isArray(msg?.reasoning_summary)) {
      for (const part of msg.reasoning_summary)
        if (part?.type === 'summary_text' && typeof part.text === 'string') summary?.(part.text);
    } else if (Array.isArray(msg?.reasoning_details)) {
      for (const part of msg.reasoning_details)
        if (part?.type === 'reasoning.summary' && typeof part.summary === 'string') summary?.(part.summary);
    }
    if (typeof msg?.content === 'string') {
      text += msg.content;
      emit(msg.content);
    }
    for (const [k, part] of (msg?.tool_calls ?? []).entries()) {
      const i = part.index ?? k;
      if (!Number.isInteger(i) || i < 0 || i >= 8) throw Error('Invalid tool call index');
      const c = (calls[i] ??= { id: '', type: 'function', function: { name: '', arguments: '' } });
      c.id += part.id ?? '';
      c.function.name += part.function?.name ?? '';
      c.function.arguments += part.function?.arguments ?? '';
    }
  }
  if (res.headers.get('content-type')?.includes('text/event-stream')) {
    if (!res.body) throw Error('Missing RelayPool response stream');
    const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
    let pending = '',
      size = 0;
    try {
      while (true) {
        const { value, done } = await reader.read();
        size += value?.length ?? 0;
        if (size > 2000000) throw Error('Response too large');
        pending += (value ?? '') + (done ? '\n' : '');
        const lines = pending.split(/\r?\n/);
        pending = lines.pop()!;
        for (const line of lines) {
          if (!line.startsWith('data:')) continue;
          const s = line.slice(5).trim();
          if (s === '[DONE]') {
            ended = true;
            break;
          }
          if (s) accept(JSON.parse(s));
        }
        if (done || ended) break;
      }
    } finally {
      await reader.cancel().catch(() => {});
    }
    if (!ended) throw Error('RelayPool stream interrupted.');
  } else accept(await res.json());
  if (finish === 'length') throw Error('Output truncated. Try a smaller request.');
  if (!text && !calls.length) throw Error('Empty response from RelayPool.');
  if (Array.from(calls).some((c) => !c?.id || !c.function?.name)) throw Error('Incomplete tool call.');
  return { role: 'assistant', content: text, ...(calls.length ? { tool_calls: calls } : {}) };
}

interface ChatEvents {
  start(): void;
  text(chunk: string): void;
  summary(chunk: string): void;
  message(completed: Message): void;
  tool(call: Call): Promise<string>;
}

// Keep the initial instructions and current request. Remove entire old
// exchanges to fit the hosted relay, never individual tool receipts.
function fitRequest(body: { messages: Message[] }) {
  const messages = body.messages;
  const encoder = new TextEncoder();
  while (messages.length > 80 || encoder.encode(JSON.stringify(body)).length > 140_000) {
    const user = messages.map(m => m.role).lastIndexOf('user');
    if (user > 1) {
      messages.splice(1, 2); // earlier user and assistant
      continue;
    }
    const next = messages.findIndex((m, i) => i > user + 1 && m.role === 'assistant');
    if (next < 0) throw Error('The current request is too large. Share less context or shorten your prompt.');
    messages.splice(user + 1, next - user - 1);
  }
}

export async function runChat(
  cfg: Relay, signal: AbortSignal, messages: Message[], agent: boolean, events: ChatEvents, send = relay,
) {
  const body = {
    model: cfg.model,
    messages,
    stream: true,
    max_tokens: 4096,
    ...(cfg.effort ? { reasoning_effort: cfg.effort } : {}),
    ...(agent ? { tools } : {}),
  };
  for (;;) {
    signal.throwIfAborted();
    fitRequest(body);
    events.start();
    // Each request gets its own network deadline. Stop cancels the entire run.
    const attempt = AbortSignal.any([signal, AbortSignal.timeout(180_000)]);
    const res = await send(cfg, attempt, body);
    const msg = await completion(
      res,
      chunk => { attempt.throwIfAborted(); events.text(chunk); },
      chunk => { attempt.throwIfAborted(); events.summary(chunk); },
    );
    attempt.throwIfAborted();
    events.message(msg);
    if (!msg.tool_calls) return msg.content;
    if (!agent) throw Error('The model requested tools in Ask mode.');
    messages.push(msg);
    let remaining = 6500;
    for (const call of msg.tool_calls) {
      signal.throwIfAborted();
      const result = await events.tool(call);
      signal.throwIfAborted();
      const content = result.slice(0, remaining);
      remaining -= content.length;
      messages.push({ role: 'tool', content: content || 'Tool output limit', tool_call_id: call.id });
    }
  }
}
export function searchDocs(parts: string[], query: string, budget: number) {
  const terms = [...new Set(query.toLowerCase().match(/[a-z_@][a-z0-9_:]*/g) ?? [])]
    .filter(
      (t) =>
        t.length > 1 &&
        !/^(what|is|how|on|this|that|in|the|code|for|to|my|and|can|does|of|do|you|it|as|if|let|fn)$/.test(t),
    )
    .slice(0, 48)
    .map((t) => (t.length > 4 && t.endsWith('s') ? t.slice(0, -1) : t));
  const scores = parts
    .map((text) => {
      const doc = text.toLowerCase(),
        head = doc.split('\n')[0];
      const words = new Set(doc.match(/[a-z_@][a-z0-9_:]*/g));
      return {
        text,
        score: terms.reduce(
          (n, w) => n + (words.has(w) ? 6 : doc.includes(w) ? 1 : 0) + (head.includes(w) ? 8 : 0),
          0,
        ),
      };
    })
    .sort((a, b) => b.score - a.score);
  let result = '';
  for (const { text, score } of scores) {
    if (!score || result.length >= budget) break;
    result += text + '\n\n';
  }
  return result.slice(0, budget);
}
function tool(name: string, description: string, props: Record<string, string>) {
  return {
    type: 'function',
    function: {
      name,
      description,
      parameters: {
        type: 'object',
        properties: Object.fromEntries(
          Object.entries(props).map(([k, description]) => [k, { type: 'string', description }]),
        ),
        required: Object.keys(props),
        additionalProperties: false,
      },
    },
  };
}
export const tools = [
  tool('reference', 'Search current Ember and EmberASM docs, syntax, examples or instructions.', {
    query: 'short terms',
  }),
  tool('read', 'Read numbered lines in the shared scope, or list available files.', {
    path: 'exact path, or empty string to list files',
    line: 'first line or file number, starting at 1',
  }),
  tool('search', 'Find literal text across attached code.', { query: 'symbol or text' }),
  tool(
    'check',
    'Compile a scratch program. In workspace scope, build or run a shared entry in an isolated CPU simulator without hardware, network or disk access.',
    { language: 'ember or asm for scratch code, build or run for workspace', source: 'scratch code, or workspace entry path (empty string uses current entry)' },
  ),
  tool(
    'propose',
    'Apply one exact, unique replacement in shared editable code immediately. In workspace mode, use empty before to create a new file.',
    { path: 'exact path', before: 'exact code without line numbers, or empty for new or empty file', after: 'replacement code' },
  ),
];
export interface Attachment {
  path: string;
  line: number;
  code: string;
  editable: boolean;
}
export function workspaceContext(files: Attachment[], entry: string, tabs: string[], active?: string) {
  const paths = new Set(files.map(f => f.path));
  // File contents stay local until the agent explicitly asks for them.
  const listing = [...paths].slice(0, 30);
  return {
    scope: 'workspace', active: active && paths.has(active) ? active : undefined,
    entry, openTabs: tabs.filter(path => paths.has(path)).slice(0, 30),
    files: listing, totalFiles: paths.size,
    ...(listing.length < paths.size ? { nextFile: listing.length + 1 } : {}),
  };
}
export function replacement(a: Attachment, before: string, after: string) {
  if (!a.editable) throw Error('Read-only file.');
  if (!a.code && !before && after) return { offset: 0, before, after };
  const offset = a.code.indexOf(before);
  if (!before || offset < 0 || a.code.lastIndexOf(before) !== offset || before === after)
    throw Error('Choose one unique, exact snippet to replace.');
  return { offset, before, after };
}
export function readScope(files: Attachment[], name: string, args: Record<string, string>) {
  const hits: string[] = [];
  let left = 5000;
  if (name === 'read' && !args.path) {
    const start = Math.max(0, (parseInt(args.line) || 1) - 1);
    for (let i = start; i < files.length; i++) {
      const hit = (i + 1) + ' ' + files[i].path;
      if (hit.length > left || hits.length >= 80) {
        hits.push('Next file number ' + (i + 1));
        break;
      }
      hits.push(hit);
      left -= hit.length + 1;
    }
    return hits.join('\n') || 'No more files.';
  }
  for (const f of files) {
    if (name === 'read' && args.path !== f.path) continue;
    const start = name === 'read' ? Math.max(0, (parseInt(args.line) || 1) - f.line) : 0;
    const lines = f.code.split('\n');
    for (let i = start; i < lines.length; i++) {
      if (name === 'search' && !lines[i].toLowerCase().includes(args.query.toLowerCase())) continue;
      const hit = (f.path + ':' + (i + f.line) + ' ' + lines[i]).slice(0, left);
      hits.push(hit);
      left -= hit.length;
      if (left <= 0 || hits.length >= 80) return hits.join('\n');
    }
  }
  return hits.join('\n') || 'No matching code in shared context.';
}
