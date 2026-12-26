import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';

// Browsers don't propagate the entry point's query to its imports. Give the
// entire release one cache key. toolchain.js forwards its own query to WASM.
const files = process.argv.slice(2);
const hash = createHash('sha256');
for (const file of files) hash.update(file).update(readFileSync(file));
const version = hash.digest('hex').slice(0, 16);

for (const file of files) {
  if (!file.endsWith('.js') && !file.endsWith('.html')) continue;
  const source = readFileSync(file, 'utf8');
  const assets = file.endsWith('.html') ? /(?:app\.js|style\.css|ide\.js|ide\.css|hardware\.css)(?=")/g : /(?<=['"])\.\/[^'"]+\.js(?=['"])/g;
  writeFileSync(file, source.replace(assets, asset => `${asset}?v=${version}`));
}
