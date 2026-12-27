import http from 'node:http';
import { signal } from './rooms.mjs';
import { readFile } from 'node:fs/promises';

const files: Record<string, [string, string]> = {
  '/': ['next/index.html', 'text/html; charset=utf-8'],
  '/next/': ['next/alias.html', 'text/html; charset=utf-8'],
  '/next/ember.png': ['next/ember.png', 'image/png'],
  '/next/font-license.txt': ['next/font-license.txt', 'text/plain; charset=utf-8'],
  '/next/chat.js': ['next/chat.js', 'text/javascript; charset=utf-8'],
  '/next/chat.html': ['next/chat.html', 'text/html; charset=utf-8'],
  '/next/app.js': ['next/app.js', 'text/javascript; charset=utf-8'],
  '/next/worker.js': ['next/worker.js', 'text/javascript; charset=utf-8'],
  '/next/ember_next.js': ['next/ember_next.js', 'text/javascript; charset=utf-8'],
  '/next/ember_next_bg.wasm': ['next/ember_next_bg.wasm', 'application/wasm'],
  '/next/ember_cpu_web.wasm': ['next/ember_cpu_web.wasm', 'application/wasm'],
  '/classic/': ['index.html', 'text/html; charset=utf-8'],
  '/mono.woff2': ['mono.woff2', 'font/woff2'],
  '/mono-license.txt': ['mono-license.txt', 'text/plain; charset=utf-8'],
  '/hardware.css': ['hardware.css', 'text/css; charset=utf-8'],
  '/template-sources.js': ['template-sources.js', 'text/javascript; charset=utf-8'],
  '/device-files.js': ['device-files.js', 'text/javascript; charset=utf-8'],
  '/hardware.js': ['hardware.js', 'text/javascript; charset=utf-8'],
  '/register-reference.js': ['register-reference.js', 'text/javascript; charset=utf-8'],
  '/keyboard.js': ['keyboard.js', 'text/javascript; charset=utf-8'],
  '/sdk.js': ['sdk.js', 'text/javascript; charset=utf-8'],
  '/sdk-loader.js': ['sdk-loader.js', 'text/javascript; charset=utf-8'],
  '/bus.js': ['bus.js', 'text/javascript; charset=utf-8'],
  '/machine.js': ['machine.js', 'text/javascript; charset=utf-8'],
  '/text720.js': ['text720.js', 'text/javascript; charset=utf-8'],
  '/board-render.js': ['board-render.js', 'text/javascript; charset=utf-8'],
  '/board-session.js': ['board-session.js', 'text/javascript; charset=utf-8'],
  '/board-worker.js': ['board-worker.js', 'text/javascript; charset=utf-8'],
  '/sdk.txt': ['sdk.txt', 'text/plain; charset=utf-8'],
  '/typescript-license.txt': ['typescript-license.txt', 'text/plain; charset=utf-8'],
  '/sdk-typescript.js': ['sdk-typescript.js', 'text/javascript; charset=utf-8'],
  '/board.js': ['board.js', 'text/javascript; charset=utf-8'],
  '/ide.css': ['ide.css', 'text/css; charset=utf-8'],
  '/ide-reference.json': ['ide-reference.json', 'application/json; charset=utf-8'],
  '/ide-stdlib.json': ['ide-stdlib.json', 'application/json; charset=utf-8'],
  '/chat-markdown.js': ['chat-markdown.js', 'text/javascript; charset=utf-8'],
  '/marked.js': ['marked.js', 'text/javascript; charset=utf-8'],
  '/marked-license.txt': ['marked-license.txt', 'text/plain; charset=utf-8'],
  '/ide-chat.js': ['ide-chat.js', 'text/javascript; charset=utf-8'],
  '/test-worker.js': ['test-worker.js', 'text/javascript; charset=utf-8'],
  '/ide-frames.js': ['ide-frames.js', 'text/javascript; charset=utf-8'],
  '/ide-check.js': ['ide-check.js', 'text/javascript; charset=utf-8'],
  '/ide-relay.js': ['ide-relay.js', 'text/javascript; charset=utf-8'],
  '/collab.js': ['collab.js', 'text/javascript; charset=utf-8'],
  '/collab-license.txt': ['collab-license.txt', 'text/plain; charset=utf-8'],
  '/ide.js': ['ide.js', 'text/javascript; charset=utf-8'],
  '/ide-toml.js': ['ide-toml.js', 'text/javascript; charset=utf-8'],
  '/ide-language.js': ['ide-language.js', 'text/javascript; charset=utf-8'],
  '/ide-text.js': ['ide-text.js', 'text/javascript; charset=utf-8'],
  '/ide-zip.js': ['ide-zip.js', 'text/javascript; charset=utf-8'],
  '/fflate.js': ['fflate.js', 'text/javascript; charset=utf-8'],
  '/fflate-license.txt': ['fflate-license.txt', 'text/plain; charset=utf-8'],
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
  '/vs/base/browser/ui/codicons/codicon/codicon.ttf': [
    'vs/base/browser/ui/codicons/codicon/codicon.ttf',
    'font/ttf',
  ],
  '/vs/LICENSE': ['vs/LICENSE', 'text/plain; charset=utf-8'],
  '/vs/ThirdPartyNotices.txt': ['vs/ThirdPartyNotices.txt', 'text/plain; charset=utf-8'],
  '/github.js': ['github.js', 'text/javascript; charset=utf-8'],
  '/value.js': ['value.js', 'text/javascript; charset=utf-8'],
  '/types.js': ['types.js', 'text/javascript; charset=utf-8'],
  '/toolchain.js': ['toolchain.js', 'text/javascript; charset=utf-8'],
  '/analysis.js': ['analysis.js', 'text/javascript; charset=utf-8'],
  '/language.js': ['language.js', 'text/javascript; charset=utf-8'],
  '/compiler.js': ['compiler.js', 'text/javascript; charset=utf-8'],
  '/cpu.js': ['cpu.js', 'text/javascript; charset=utf-8'],
  '/debugger.js': ['debugger.js', 'text/javascript; charset=utf-8'],
  '/assembler.js': ['assembler.js', 'text/javascript; charset=utf-8'],
  '/program-storage.js': ['program-storage.js', 'text/javascript; charset=utf-8'],
  '/ember_cpu_web.wasm': ['ember_cpu_web.wasm', 'application/wasm'],
};

http
  .createServer(async (req, res) => {
    const { pathname: path, search } = new URL(req.url ?? '', 'http://localhost');
    if (['/next', '/classic'].includes(path) && ['GET', 'HEAD'].includes(req.method ?? '')) {
      return res.writeHead(308, { location: '.' + path + '/' + search }).end();
    }
    if (['/ide', '/ide/', '/ide.html', '/index.html'].includes(path) && ['GET', 'HEAD'].includes(req.method ?? '')) {
      // Relative locations preserve the app mount point behind a reverse proxy.
      const location = (path === '/ide/' ? '../' : './') + search;
      return res.writeHead(308, { location }).end();
    }
    // Browser peers resolve the signaling endpoint relative to location.href.
    // Native peers and previously opened tabs still use the root endpoint.
    if (path === '/signal' || path === '/classic/signal') return signal(req, res);
    if (path === '/healthz') return res.writeHead(200).end('ok');
    if (path === '/connected') {
      res.writeHead(200, {
        'content-type': 'text/html; charset=utf-8',
        'cache-control': 'no-store, no-transform',
        'referrer-policy': 'no-referrer',
        'content-security-policy':
          "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'",
      });
      return res.end(`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1"><title>Ember chat</title>
    <style>body{background:#13161d;color:#dce2ee;font:16px system-ui;text-align:center;padding:15vh 10px}</style>
    <p>Return to your Ember IDE tab to continue.</p>
    <script>
      const [challenge,code,port]=location.hash.slice(1).split('.');
      history.replaceState(null,'','./connected');
      const valid=x=>/^[a-f0-9]{64}$/.test(x);
      const local=p=>/^[0-9]{4,5}$/.test(p)&&Number(p)>=1024&&Number(p)<=65535;
      if(challenge==='desktop'&&valid(code)&&local(port)){
        const message=document.querySelector('p');
        message.textContent='Continue only if Ember desktop on this computer is showing '+code.slice(0,8)+'.';
        const start=document.createElement('button');
        start.textContent='Continue to Pocket ID';
        start.onclick=()=>{
          sessionStorage.setItem('ember-desktop-'+code,port);
          location.replace('https://dashboard.clung.us/ember-connect?challenge='+code);
        };
        message.after(start);
      }else if(valid(challenge)&&valid(code)){
        const key='ember-desktop-'+challenge;
        const callback=sessionStorage.getItem(key);
        if(local(callback)){
          sessionStorage.removeItem(key);
          location.replace('http://127.0.0.1:'+callback+'/finish/'+challenge+'#'+code);
        }else{
          const channel=new BroadcastChannel('ember-'+challenge);
          channel.postMessage(code);channel.close();setTimeout(()=>window.close(),250);
        }
      }
    </script>`);
    }
    if (['/relay/models', '/relay/chat/completions', '/relay/responses', '/relay/disconnect'].includes(path)) {
      res.setHeader('cache-control', 'private, no-store, no-transform');
      if (!/^Bearer [0-9a-f]{64}\.[0-9a-f]{64}$/.test(req.headers.authorization ?? ''))
        return res.writeHead(401).end();
      if (!process.env.DATA_DIR) return res.writeHead(503).end();
      const upstream = http.request(
        {
          socketPath: process.env.DATA_DIR + '/chat.sock',
          path: path.slice('/relay'.length),
          method: req.method,
          headers: {
            authorization: req.headers.authorization!,
            'content-type': req.headers['content-type'] ?? 'application/json',
          },
        },
        (reply) => {
          res.writeHead(reply.statusCode ?? 502, {
            'content-type': reply.headers['content-type'] ?? 'application/json',
            'x-content-type-options': 'nosniff',
          });
          reply.on('error', () => res.destroy()).pipe(res);
        },
      );
      upstream.on('error', () => {
        if (!res.headersSent) res.writeHead(503).end();
        else res.destroy();
      });
      res.on('close', () => upstream.destroy());
      req.pipe(upstream);
      return;
    }
    const file = files[path];
    if (!file || !['GET', 'HEAD'].includes(req.method ?? '')) return res.writeHead(404).end('Not found');
    try {
      const gpuiBinary = path === '/next/ember_next_bg.wasm';
      const useBrotli = gpuiBinary && /(?:^|,)\s*br\s*(?:,|$)/i.test(req.headers['accept-encoding'] ?? '');
      const data = await readFile(new URL('./' + file[0] + (useBrotli ? '.br' : ''), import.meta.url));
      res.writeHead(200, {
        ...(gpuiBinary ? {'Vary': 'Accept-Encoding'} : {}),
        ...(useBrotli ? {'Content-Encoding': 'br'} : {}),
        'Content-Type': file[1],
        'X-Content-Type-Options': 'nosniff',
        'Cache-Control': 'no-cache',
      });
      res.end(req.method === 'HEAD' ? undefined : data);
    } catch {
      res.writeHead(path.startsWith('/next/') ? 404 : 500).end('Asset unavailable');
    }
  })
  .listen(process.env.SOCKET_PATH);
