export interface Relay {
  base: string;
  token: string;
  model: string;
  effort: string;
}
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
  const url = endpoint(cfg.base) + (body ? '/responses' : '/models');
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
  // The Responses transport reads a bounded error code and parameter on
  // HTTP 400 so the shared Pi loop can distinguish rejected continuations.
  if (body && res.status === 400) return res;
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
export interface Attachment {
  path: string;
  line: number;
  code: string;
  editable: boolean;
}
