// Build-only imports. QuickJS has no file system, network or Node modules.
import { build } from 'esbuild';
import { sources } from '../../deploy/template-sources.mts';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const outdir = process.argv[2];
writeFileSync(join(outdir, 'text720.ts'), sources.Text720);

// Ship the source snippets only. Keep the DOM-based board editor out of
// the binary and report stale template names at build time.
for (const [file, start, target] of [
  ['board-example', 'const asmExample =', 'keyboard.asm'],
  ['sdk-loader', 'export function counterDemo(', 'counter.mbr'],
  ['text720', 'export function demo720()', 'text720.mbr'],
]) {
  const code = readFileSync('web/' + file + '.ts', 'utf8').split(start)[1]?.split('`')[1];
  if (!code) throw Error('Missing hardware demo ' + target);
  writeFileSync(join(outdir, target), code.replace('${base.toString(16).toUpperCase()}', 'E0000'));
}

await build({
  entryPoints: ['ide/hardware/host.ts'],
  bundle: true,
  platform: 'neutral',
  target: 'es2022',
  format: 'iife',
  globalName: 'host',
  define: { 'import.meta.url': '""' },
  footer: { js: 'host;' },
  outfile: join(outdir, 'host.js'),
  plugins: [{
    name: 'native-sdk',
    setup(build) {
      // Native TOML handling happens in Rust. Never bundle the WASM bootstrap.
      build.onResolve({ filter: /\/(toolchain|template-sources)\.js$/ }, ({ path }) =>
        ({ path, namespace: 'native' }));
      build.onLoad({ filter: /.*/, namespace: 'native' }, ({ path }) => ({
        contents: path.endsWith('toolchain.js')
          ? "export const Op = {}; export function toml() { throw Error('Native TOML only'); }"
          : 'export const templates = ' + JSON.stringify(sources),
      }));
    },
  }],
});
await build({
  entryPoints: ['web/sdk.ts'],
  format: 'esm',
  target: 'es2022',
  outfile: join(outdir, 'sdk.js'),
});
