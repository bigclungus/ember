// Regenerate the committed artwork when the web IDE logo changes. See RELEASE.md.
// This is a maintainer task. Desktop builds don't need a rasterizer.
const { readFileSync, writeFileSync } = require('node:fs');
const { resolve } = require('node:path');
const { Resvg } = require('@resvg/resvg-js');

const root = resolve(__dirname, '../..');
const html = readFileSync(resolve(root, 'web/index.html'), 'utf8');
const match = html.match(/<div class="brand">\s*<svg[^>]*viewBox="0 0 30 36"[^>]*>([\s\S]*?)<\/svg>/);
if (!match || !match[1].includes('<path')) throw Error('Cannot find the Ember brand in web/index.html');
const paths = match[1].trim().replace(/\s+/g, ' ').replaceAll(' /> <path', ' />\n    <path');
const output = (name, data) => writeFileSync(resolve(root, 'ide', name), data);
const png = (svg, width) => new Resvg(svg, {fitTo: {mode: 'width', value: width}}).render().asPng();

const mark = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 36">${paths}</svg>`;
const tile = (inset) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${-inset} ${-inset} ${112 + 2*inset} ${112 + 2*inset}">
  <rect width="112" height="112" rx="26" fill="#13161d"/>
  <rect x="0.5" y="0.5" width="111" height="111" rx="25.5" fill="none" stroke="#373d49"/>
  <g transform="translate(25 20) scale(2)">
    ${paths}
  </g>
</svg>
`;

output('assets/ember.png', png(mark, 100));
output('assets/ember-app.png', png(tile(13.6), 1024));
output('packaging/linux/us.clung.ember.ide.svg', tile(4));

// ICONDIR followed by ICONDIRENTRY records and full-color PNG frames.
const sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256];
const header = Buffer.alloc(6 + sizes.length * 16);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(sizes.length, 4);
let offset = header.length;
const frames = sizes.map((size, i) => {
  const frame = png(tile(4), size);
  const entry = 6 + i * 16;
  header[entry] = header[entry + 1] = size % 256;
  header.writeUInt16LE(1, entry + 4);
  header.writeUInt16LE(32, entry + 6);
  header.writeUInt32LE(frame.length, entry + 8);
  header.writeUInt32LE(offset, entry + 12);
  offset += frame.length;
  return frame;
});
output('assets/ember.ico', Buffer.concat([header, ...frames]));
