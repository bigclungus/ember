import { keywords, sourceToken, lex } from './language.js';
import { ops, registers } from './assembler.js';

type Mode = 'source' | 'assembly';
type Color = 'comment' | 'keyword' | 'number' | 'type' | 'symbol' | 'operator' |
  'directive' | 'register' | 'string' | 'constant' | 'instruction';
interface Run { text: string; color?: Color }

const source = new RegExp(sourceToken, 'g');
// The assembler doesn't escape quotes. An unfinished literal ends at the newline.
const assembly = /;[^\n]*|"[^"\n]*"?|'[^'\n]*'?|@[a-z]+(?::[a-z]*)?|%[a-z_]\w*|[a-z_]\w*:?|0x[\da-f]+|0b[01]+|\d+|[#\[\]+-]/gi;
const devices = new Set(['lamp','switch','textin','textout']);

function sourceColor(text: string, line: string, end: number): Color | undefined {
  if (text.startsWith('@!include') || text.startsWith('@!repo')) return 'directive';
  if (text.startsWith('//')) return 'comment';
  if (/^\d/.test(text) || text === 'true' || text === 'false') return 'number';
  if (text[0] === '"' || text[0] === "'") return 'string';
  if (text === 'switch' && /^\s+[a-z_]\w*\s*\{/i.test(line.slice(end))) return 'keyword';
  if (/^[A-Z]/.test(text)) return 'type';
  if (['byte','uint','int','char','bool'].includes(text) || devices.has(text)) return 'type';
  if ((text === 'size' || text === 'ptr') && line[end-text.length-1] === '.') return 'symbol';
  if (keywords.has(text)) return 'keyword';
  if (/^[a-z_]/i.test(text) && /^\s*(?:\(|<[^\n]*>\s*\()/.test(line.slice(end))) return 'symbol';
  if (/^[+\-*/%!=<>&|^]/.test(text)) return 'operator';
}

// Preserve every character, including gaps skipped by the tolerant source scanner.
export function colorLine(line: string, mode: Mode): Run[] {
  const runs: Run[] = [];
  let cursor = 0, head = true, definition = false;
  for (const match of line.matchAll(mode === 'source' ? source : assembly)) {
    const text = match[0], start = match.index, end = start + text.length;
    let color: Color | undefined;
    if (mode === 'source') color = sourceColor(text,line,end);
    else {
      const upper = text.toUpperCase();
      if (text[0] === ';') color = 'comment';
      else if (/^["']/.test(text)) color = 'string';
      else if (/^[@#]/.test(text)) color = 'directive';
      else if (text[0] === '%' || definition) color = 'constant';
      else if (/^\d/.test(text)) color = 'number';
      else if (text.endsWith(':')) color = 'symbol';
      else if (head && Object.hasOwn(ops,upper)) color = 'instruction';
      else if (upper === 'BYTE') color = 'type';
      else if (registers.includes(upper)) color = 'register';
      else if (!head && /^[a-z_]/i.test(text)) color = 'symbol';
      else if (/^[\[\]+-]/.test(text)) color = 'operator';
      head = text.endsWith(':');
      definition = upper === '@PP:DEFINE';
    }
    if (!color) continue;
    if (start > cursor) runs.push({text:line.slice(cursor,start)});
    runs.push({text,color});
    cursor = end;
  }
  if (cursor < line.length) runs.push({text:line.slice(cursor)});
  return runs;
}

// A line can contain Ember, one or more asm bodies, then more Ember.
type Range = [number,number];
export function assemblyRanges(source: string) {
  const ranges = new Map<number,Range[]>();
  if (!source.includes('asm')) return ranges;
  for (const token of lex(source,[],true)) {
    if (token.kind !== 'assembly') continue;
    const row = token.line-1, start = token.col-1;
    const parts = ranges.get(row) ?? [];
    parts.push([start,start+token.text.length]);
    ranges.set(row,parts);
  }
  return ranges;
}

export function colorMixed(line: string, mode: Mode, ranges?: Range[]) {
  if (!ranges) return colorLine(line,mode);
  let pos = 0;
  const runs: Run[] = [];
  for (const [start,end] of ranges) {
    runs.push(...colorLine(line.slice(pos,start),'source'),...colorLine(line.slice(start,end),'assembly'));
    pos = end;
  }
  return runs.concat(colorLine(line.slice(pos),'source'));
}

function paint(line: string, mode: Mode, ranges?: Range[]) {
  const row = document.createElement('span');
  for (const {text,color} of colorMixed(line,mode,ranges)) {
    if (!color) { row.append(text); continue; }
    const token = document.createElement('span');
    token.className = 'tok-' + color;
    token.textContent = text;
    row.append(token);
  }
  return row;
}

// Keep the textarea in charge of input, selection, undo and accessibility.
// Translate the paint layer by the actual scroll offsets, including at the
// right and bottom edges where native scrollbars change the viewport size.
export function highlightEditor(editor: HTMLTextAreaElement, mode: Mode) {
  const clip = document.createElement('div');
  clip.className = 'syntax syntax-' + mode;
  clip.setAttribute('aria-hidden','true');
  const ink = document.createElement('div');
  clip.append(ink);
  editor.before(clip);
  function scroll() {
    ink.style.transform = 'translate(' + -editor.scrollLeft + 'px,' + -editor.scrollTop + 'px)';
  }
  let previous: string[] = [];
  let priorRanges = new Map<number,Range[]>();
  function update() {
    const next = editor.value.split(/(?<=\n)/);
    const ranges = mode === 'source' ? assemblyRanges(editor.value) : new Map<number,Range[]>();
    const same = (a: number,b: number) => previous[a] === next[b] && String(priorRanges.get(a)) === String(ranges.get(b));
    let start = 0, oldEnd = previous.length, end = next.length;
    while (start < oldEnd && same(start,start)) start++;
    while (oldEnd > start && end > start && same(oldEnd-1,end-1)) {
      oldEnd--; end--;
    }
    const fragment = document.createDocumentFragment();
    for (let i=start; i<end; i++) fragment.append(paint(next[i],mode,ranges.get(i)));
    for (let i=oldEnd-1; i>=start; i--) ink.children[i].remove();
    ink.insertBefore(fragment,ink.children[start] ?? null);
    previous = next;
    priorRanges = ranges;
    scroll();
  }
  update();
  editor.classList.add('highlighted');
  editor.addEventListener('input',update);
  editor.addEventListener('scroll',scroll);
  return update;
}
