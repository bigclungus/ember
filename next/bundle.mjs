import { build } from 'esbuild';
import { resolve } from 'node:path';

// Use the exact same generated TypeScript snippets as the native hardware
// bridge. Workspace peripherals are still loaded only by the board worker.
await build({
  entryPoints: ['next/app.ts', 'next/worker.ts'],
  bundle: true,
  minify: true,
  format: 'esm',
  target: 'es2022',
  external: ['node:*'],
  outdir: process.argv[2],
  plugins: [{
    name: 'board-templates',
    setup(ctx) {
      ctx.onResolve({filter: /\/template-sources\.js$/}, () => ({
        path: resolve('dist/template-sources.js'),
      }));
    },
  }],
});
