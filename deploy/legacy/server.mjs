import http from 'node:http';

// Keep old bookmarks and asset requests working on the same browser origin.
http.createServer((req, res) => {
  const url = new URL('http://localhost' + req.url);
  if (url.pathname === '/healthz') return res.writeHead(200).end('ok');
  const path = url.pathname === '/toy_cpu_web.wasm' ? '/ember_cpu_web.wasm' : url.pathname;
  res.writeHead(307, { Location: '/ember' + path + url.search, 'Cache-Control': 'no-store' }).end();
}).listen(process.env.SOCKET_PATH);
