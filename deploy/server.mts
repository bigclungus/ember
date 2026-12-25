import http from 'node:http';
import { readFile } from 'node:fs/promises';

const files: Record<string, [string, string]> = {
  '/': ['index.html', 'text/html; charset=utf-8'],
  '/ide': ['ide.html', 'text/html; charset=utf-8'],
  '/mono.woff2': ['mono.woff2', 'font/woff2'],
  '/mono-license.txt': ['mono-license.txt', 'text/plain; charset=utf-8'],
  '/ide.html': ['ide.html', 'text/html; charset=utf-8'],
  '/ide.css': ['ide.css', 'text/css; charset=utf-8'],
  '/ide-reference.json': ['ide-reference.json', 'application/json; charset=utf-8'],
  '/ide-chat.js': ['ide-chat.js', 'text/javascript; charset=utf-8'],
  '/ide-check.js': ['ide-check.js', 'text/javascript; charset=utf-8'],
  '/ide-relay.js': ['ide-relay.js', 'text/javascript; charset=utf-8'],
  '/ide.js': ['ide.js', 'text/javascript; charset=utf-8'],
  '/ide-language.js': ['ide-language.js', 'text/javascript; charset=utf-8'],
  '/ide-files.js': ['ide-files.js', 'text/javascript; charset=utf-8'],
  '/runtime.js': ['runtime.js', 'text/javascript; charset=utf-8'],
  '/codicon.css': ['codicon.css', 'text/css; charset=utf-8'],
  '/codicon.ttf': ['codicon.ttf', 'font/ttf'],
  '/codicon-license.txt': ['codicon-license.txt', 'text/plain; charset=utf-8'],
  '/codicon-code-license.txt': ['codicon-code-license.txt', 'text/plain; charset=utf-8'],
  '/vs/loader.js': ['vs/loader.js', 'text/javascript; charset=utf-8'],
  '/vs/editor/editor.main.js': ['vs/editor/editor.main.js', 'text/javascript; charset=utf-8'],
  '/vs/editor/editor.main.css': ['vs/editor/editor.main.css', 'text/css; charset=utf-8'],
  '/vs/base/worker/workerMain.js': ['vs/base/worker/workerMain.js', 'text/javascript; charset=utf-8'],
  '/vs/base/browser/ui/codicons/codicon/codicon.ttf': ['vs/base/browser/ui/codicons/codicon/codicon.ttf', 'font/ttf'],
  '/vs/LICENSE': ['vs/LICENSE', 'text/plain; charset=utf-8'],
  '/vs/ThirdPartyNotices.txt': ['vs/ThirdPartyNotices.txt', 'text/plain; charset=utf-8'],
  '/github.js': ['github.js', 'text/javascript; charset=utf-8'],
  '/value.js': ['value.js', 'text/javascript; charset=utf-8'],
  '/types.js': ['types.js', 'text/javascript; charset=utf-8'],
  '/toolchain.js': ['toolchain.js', 'text/javascript; charset=utf-8'],
  '/analysis.js': ['analysis.js', 'text/javascript; charset=utf-8'],
  '/syntax.js': ['syntax.js', 'text/javascript; charset=utf-8'],
  '/language.js': ['language.js', 'text/javascript; charset=utf-8'],
  '/compiler.js': ['compiler.js', 'text/javascript; charset=utf-8'],
  '/studio.js': ['studio.js', 'text/javascript; charset=utf-8'],
  '/app.js': ['app.js', 'text/javascript; charset=utf-8'],
  '/cpu.js': ['cpu.js', 'text/javascript; charset=utf-8'],
  '/debugger.js': ['debugger.js', 'text/javascript; charset=utf-8'],
  '/assembler.js': ['assembler.js', 'text/javascript; charset=utf-8'],
  '/program-storage.js': ['program-storage.js', 'text/javascript; charset=utf-8'],
  '/style.css': ['style.css', 'text/css; charset=utf-8'],
  '/ember_cpu_web.wasm': ['ember_cpu_web.wasm', 'application/wasm'],
};

http.createServer(async (req, res) => {
  const path = new URL(req.url ?? '', 'http://localhost').pathname;
  if (path === '/healthz') return res.writeHead(200).end('ok');
  const file = files[path];
  if (!file || !['GET', 'HEAD'].includes(req.method ?? '')) return res.writeHead(404).end('Not found');
  try {
    const data = await readFile(new URL(`./${file[0]}`, import.meta.url));
    res.writeHead(200, { 'Content-Type': file[1], 'X-Content-Type-Options': 'nosniff', 'Cache-Control': 'no-cache' });
    res.end(req.method === 'HEAD' ? undefined : data);
  } catch {
    res.writeHead(500).end('Asset unavailable');
  }
}).listen(process.env.SOCKET_PATH);
