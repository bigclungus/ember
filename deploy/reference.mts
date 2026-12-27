import { standardLibrary } from "./stdlib.mjs";
import { readFileSync, writeFileSync, readdirSync } from 'node:fs';

// Ship the public manual and the IDE language and assembly guides.
// Include both the language and the instruction set in every release.
const html = readFileSync('web/reference.html', 'utf8');
// Keep historical proposals, build instructions and future plans out of chat.
const guides = [
  'language', 'optional-semicolons', 'projects', 'interop',
  'assembly', 'cpu', 'hardware', 'ide',
];
const parts: string[] = [];
function add(title: string, body: string) {
  let part = title;
  for (const line of body.trim().split('\n')) {
    if (part.length > 800 && (line.trim() === '' || part.length + line.length > 1600)) {
      parts.push(part.trim());
      part = title;
    }
    part += '\n' + line;
  }
  if (part.trim() !== title) parts.push(part.trim());
}
for (const guide of guides) {
  const manual = readFileSync(`docs/${guide}.md`, 'utf8');
  for (const section of manual.split(/^#{1,3} /m)) {
    const [title, ...rest] = section.split('\n');
    if (title) add(title, rest.join('\n'));
  }
}
function excerpt(start: string, end?: string) {
  const i = html.indexOf(start),
    j = end ? html.indexOf(end, i) : html.length;
  if (i < 0 || j < 0) throw Error('Missing IDE reference ' + start);
  return html
    .slice(i, j)
    .replace(/<\/(?:td|th)>/g, ' | ')
    .replace(/<[^>]+>/g, '')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, '&')
    .replace(/\n[ \t]{10,}/g, '\n');
}
add('Ember guide', excerpt('<details id="guide"', '</details>'));
add('EmberASM reference', excerpt('<div id="panel-reference"'));
for (const file of readdirSync('examples'))
  if (/\.(ember|mbr|asm|emberasm)$/i.test(file))
    add('Example ' + file, readFileSync('examples/' + file, 'utf8'));
const std = standardLibrary();
for (const file of std.files) {
  for (const s of file.symbols) {
    const names = [...s.aliases, s.qualified].join(' · ');
    add(names + ' · ember-std@' + std.revision.slice(0, 8) + '/' + file.path + ':' + s.line,
      s.detail + '\n' + s.docs);
  }
}
writeFileSync('dist/ide-stdlib.json', JSON.stringify(std));
writeFileSync('dist/ide-reference.json', JSON.stringify(parts));
