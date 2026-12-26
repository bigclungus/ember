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
export async function completion(res: Response, emit: (text: string) => void): Promise<Message> {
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
  tool('read', 'Read numbered lines within the attached scope.', {
    path: 'exact path',
    line: 'first line number',
  }),
  tool('search', 'Find literal text across attached code.', { query: 'symbol or text' }),
  tool(
    'check',
    'Compile a complete Ember program or assemble a complete EmberASM program in isolation. Returns diagnostics and generated assembly. No execution.',
    { language: 'ember or asm', source: 'entire program' },
  ),
  tool(
    'propose',
    'Propose an exact, unique text replacement in an attached editable file. User reviews the diff. No change until accepted.',
    { path: 'exact path', before: 'nonempty exact code, no line numbers', after: 'replacement code' },
  ),
];
export interface Attachment {
  path: string;
  line: number;
  code: string;
  editable: boolean;
}
export function replacement(a: Attachment, before: string, after: string) {
  if (!a.editable) throw Error('Read-only file.');
  const offset = a.code.indexOf(before);
  if (!before || offset < 0 || a.code.lastIndexOf(before) !== offset || before === after)
    throw Error('Choose one unique, exact snippet to replace.');
  return { offset, before, after };
}
export function readScope(files: Attachment[], name: string, args: Record<string, string>) {
  const hits: string[] = [];
  let left = 5000;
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
