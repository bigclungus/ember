import type * as M from 'monaco-editor';
import data from './ide-toml-schema.json' with { type: 'json' };

// The compiler and board loader validate complete files. These schemas also
// work while a key, string, array or inline dependency is still being typed.
type Field = { example: string; help: string; choices?: string[] };
type Table = { help: string; fields: Record<string, Field> };
type Schema = Record<string, Table>;
const { schemas, dependency }: { schemas: Record<string, Schema>; dependency: Table } = data;

const header = /^\s*(\[\[?[\w.-]+\]\]?)/;
const key = /^\s*([\w.-]+)\s*=/;
const alias = /^\[dependencies\.[A-Za-z_]\w*\]$/;
// Mask separators inside strings without changing Monaco's UTF-16 offsets.
function code(line: string) {
  return line.replace(/"(?:[^"\\]|\\.)*"?|'[^']*'?|#.*/g, token =>
    token[0] === '#' ? '' : '_'.repeat(token.length));
}

function context(lines: string[], row: number) {
  let section = '', start = 0;
  for (let i = row - 1; i >= 0; i--) {
    const match = header.exec(lines[i]);
    if (match) {
      section = match[1];
      start = i + 1;
      break;
    }
  }
  const keys = new Set<string>();
  for (let i = start; i < lines.length && !header.test(lines[i]); i++) {
    const name = key.exec(lines[i])?.[1];
    if (i !== row && name) keys.add(name);
  }
  return { section, start, keys };
}

function listedMembers(lines: string[]) {
  const start = lines.findIndex(l => header.exec(l)?.[1] === '[workspace]') + 1;
  const members = new Set<string>();
  for (let i = start; i < lines.length && !header.test(lines[i]); i++) {
    const line = lines[i].slice(0, code(lines[i]).length);
    for (const m of line.matchAll(/["'](?:\.\/)?([\w./-]+?)\/?["']/g)) members.add(m[1]);
  }
  return members;
}

function folders(file: string, paths: string[], members: boolean) {
  const base = file.slice(0, file.lastIndexOf('/') + 1);
  const result = new Set<string>();
  for (const path of paths) {
    if (!path.startsWith(base)) continue;
    const entry = path.slice(path.lastIndexOf('/') + 1);
    if (!/^lib\.(mbr|ember)$/.test(entry) && !(members && /^(?:main\.(mbr|ember)|ember\.toml)$/.test(entry))) continue;
    const dir = path.slice(base.length, path.lastIndexOf('/'));
    if (/^[\w-][\w.-]*(?:\/[\w-][\w.-]*)*$/.test(dir)) result.add(members ? dir : './' + dir);
  }
  return [...result].sort();
}

type Hint = { label: string; insertText: string; detail: string; snippet?: boolean };
export function tomlHints(file: string, lines: string[], row: number, col: number, paths: string[]) {
  const line = lines[row], prefix = line.slice(0, col), suffix = line.slice(col);
  const schema = schemas[file.split('/').pop()!];
  const items: Hint[] = [];
  let from = col, to = col;
  const result = () => ({ from, to, items });
  const before = code(prefix);
  if (!schema || before.length !== prefix.length) return result();
  const { section, start, keys } = context(lines, row);
  const manifest = !!schema['[dependencies]'];
  const inMembers = section === '[workspace]' && /^\s*members\s*=\s*\[[^\]]*$/.test(
    [...lines.slice(start, row).map(code), before].join('\n').trimStart());
  const opening = /^\s*(\[.*)$/.exec(prefix);
  if (!inMembers && (opening || !prefix.trim())) {
    if (opening) {
      from -= opening[1].length;
      to += /^[\w.\]-]*/.exec(suffix)![0].length;
    }
    for (const [name, table] of Object.entries(schema)) {
      if (!name || name === '[[parts]]') continue;
      if (!name.startsWith('[[') && !name.startsWith('[nodes.') && lines.some(l => header.exec(l)?.[1] === name)) continue;
      if (name.startsWith('[nodes.') && (section !== '[[nodes]]' || keys.has(name.slice(7, -1)))) continue;
      items.push({ label: name, insertText: name, detail: table.help });
    }
    if (opening) return result();
  }

  let scope = schema[section];
  const inline = before.lastIndexOf('{') > before.lastIndexOf('}');
  const inAlias = manifest && (alias.test(section) || section === '[dependencies]' &&
    (inline || /^\s*\w+\./.test(before)));
  if (inAlias) scope = dependency;
  const fragment = inline ? before.slice(Math.max(before.lastIndexOf('{'), before.lastIndexOf(',')) + 1) : before;
  const assignment = key.exec(fragment);
  if (assignment || inMembers) {
    const name = inMembers ? 'members' : assignment![1].split('.').pop()!;
    if (manifest && section === '[dependencies]' && !inAlias) {
      if (!before.slice(assignment![0].length).trim()) {
        items.push(...aliasHints(false));
      }
      return result();
    }
    const port = section === '[nodes.ports]' || (inline && section === '[[nodes]]' && key.exec(before)?.[1] === 'ports');
    if (!port && (!scope || !Object.hasOwn(scope.fields, name))) return result();
    const spec: Field = port ? { example: '""', help: schema['[nodes.ports]'].help } : scope.fields[name];
    const separator = inMembers ? Math.max(before.lastIndexOf('['), before.lastIndexOf(',')) : before.lastIndexOf('=');
    const value = prefix.slice(separator + 1).trimStart();
    if (!port && name === 'members' && !inMembers) {
      if (!value) items.push({ label: 'members', insertText: spec.example, detail: spec.help, snippet: true });
      return result();
    }
    const quote = /^["']/.test(value) ? value[0] : '';
    if (quote && value.indexOf(quote, 1) !== -1) return result();
    from = col - value.length + quote.length;
    if (quote) {
      const close = suffix.indexOf(quote);
      if (close >= 0) to += close;
    } else to += /^[\w./-]*/.exec(suffix)![0].length;
    let choices = spec.choices;
    if (!port && (name === 'members' || name === 'path')) {
      choices = folders(file, paths, inMembers);
      if (!manifest) {
        const listed = listedMembers(lines);
        if (inMembers) choices = choices.filter(dir => !listed.has(dir));
        else if (listed.size) choices = choices.filter(dir => listed.has(dir.slice(2)));
      }
    }
    if (name === 'source') choices = paths.filter(p => p.startsWith('/') && /\.ts$/i.test(p));
    if (port) choices = lines.flatMap(l => /^\s*name\s*=\s*["'](\w+)["']/.exec(l)?.[1] ?? []);
    if (choices?.length) {
      for (const label of choices) {
        if (quote === "'" && label.includes("'")) continue;
        const escaped = quote === '"' ? JSON.stringify(label).slice(1, -1) : label;
        const insertText = quote ? escaped + (suffix.includes(quote) ? '' : quote)
          : spec.example.startsWith('"') || inMembers ? JSON.stringify(label) : label;
        items.push({ label, insertText, detail: spec.help });
      }
    } else if (!quote && !port && !inMembers) {
      items.push({ label: name, insertText: spec.example, detail: spec.help, snippet: true });
    }
    return result();
  }

  while (from && /[\w-]/.test(before[from - 1])) from--;
  to += /^[\w-]*/.exec(suffix)![0].length;
  if (manifest && section === '[dependencies]' && !inAlias) items.push(...aliasHints(true));
  if (inline) {
    if (!inAlias) return result();
    keys.clear();
    for (const match of code(line).matchAll(/[{,]\s*([\w-]+)\s*=/g))
      if (match.index! >= before.lastIndexOf('{')) keys.add(match[1]);
  }
  for (const [name, spec] of Object.entries(scope?.fields ?? {})) {
    if (keys.has(name)) continue;
    if (inAlias && (keys.has('path') || name === 'path' && (keys.has('git') || keys.has('rev')))) continue;
    const insertText = /^\s*=/.test(line.slice(to)) ? name : name + ' = ' + spec.example;
    items.push({ label: name, insertText, detail: spec.help, snippet: true });
  }
  return result();
}

function aliasHints(withName: boolean): Hint[] {
  return ['git', 'path'].map(key => {
    const spec = dependency.fields[key];
    const value = withName ? spec.example.replace(/\$\{(\d+)/g, (_, n) => '${' + (+n + 1)) : spec.example;
    return { label: key + ' dependency', insertText: (withName ? '${1:alias} = ' : '') +
      '{ ' + key + ' = ' + value + ' }', detail: spec.help, snippet: true };
  });
}

export function tomlHelp(file: string, lines: string[], row: number, col: number) {
  const schema = schemas[file.split('/').pop()!], line = lines[row];
  if (!schema || col > code(line).length) return;
  const heading = header.exec(line)?.[1];
  if (heading) return (schema['[dependencies]'] && alias.test(heading) ? dependency : schema[heading])?.help;
  const { section } = context(lines, row);
  const text = code(line);
  let start = col;
  while (start && /[\w-]/.test(text[start - 1])) start--;
  const name = text.slice(start).match(/^[\w-]*/)![0];
  if (!name || !/^\s*=/.test(text.slice(start + name.length))) return;
  if (schema['[dependencies]'] && (alias.test(section) || section === '[dependencies]')) {
    if (section === '[dependencies]' && !/[{.]/.test(text.slice(0, col))) return dependency.help;
    return dependency.fields[name]?.help;
  }
  return schema[section]?.fields[name]?.help ?? schema[section]?.help;
}

export function registerToml(m: typeof M, paths: () => Iterable<string>) {
  const id = 'ember-toml';
  m.languages.register({ id });
  m.languages.setLanguageConfiguration(id, { comments: { lineComment: '#' } });
  m.languages.setMonarchTokensProvider(id, { tokenizer: { root: [
    [/#.*/, 'comment'], [/^\s*\[+[^\]]+\]+/, 'type'],
    [/"(?:[^"\\]|\\.)*"|'[^']*'/, 'string'], [/[\w-]+(?=\s*=)/, 'keyword'],
    [/\b(?:true|false)\b/, 'keyword'], [/\b(?:0x[\da-fA-F_]+|[\d_]+)\b/, 'number'],
  ] } });
  // The Hardware Source editor owns its draft model outside the file tree.
  const path = (model: M.editor.ITextModel) => model.uri.scheme === 'inmemory' ? '/board.toml' : model.uri.path;
  m.languages.registerCompletionItemProvider(id, {
    triggerCharacters: ['[', '{', ',', '=', '"', "'", '.'],
    provideCompletionItems(model, { lineNumber, column }) {
      const { from, to, items } = tomlHints(path(model), model.getLinesContent(), lineNumber - 1, column - 1, [...paths()]);
      const range = new m.Range(lineNumber, from + 1, lineNumber, to + 1);
      return { suggestions: items.map(item => ({
        label: item.label,
        insertText: item.insertText,
        detail: item.detail,
        sortText: (item.label.startsWith('[') ? '1' : '0') + item.label,
        range,
        kind: item.snippet ? m.languages.CompletionItemKind.Property : m.languages.CompletionItemKind.Value,
        insertTextRules: item.snippet ? m.languages.CompletionItemInsertTextRule.InsertAsSnippet : undefined,
      })) };
    },
  });
  m.languages.registerHoverProvider(id, {
    provideHover(model, { lineNumber, column }) {
      const value = tomlHelp(path(model), model.getLinesContent(), lineNumber - 1, column - 1);
      if (value) return { contents: [{ value }] };
    },
  });
}
