import { libraryName } from './github.js';
import type * as M from 'monaco-editor';
import { ops, registers } from './assembler.js';
import { keywords, symbolTokens, declarationStart, type Span, type Tree } from './language.js';
import { ENTRY, sourceSpan, type Build } from './compiler.js';

export type Model = M.editor.ITextModel;
export type SymbolInfo = {
  model: Model;
  line: number;
  col: number;
  name: string;
  detail: string;
  kind: string;
  qualified?: string;
  aliases?: string[];
  declName?: string;
  docs?: string;
  path?: string;
};
const directives = [
  '@pp:define',
  '@conf:memory',
  '@conf:noStack',
  '@asm:push',
  '@asm:pop',
  '@asm:data',
  '@asm:byte',
  '@asm:address',
];
const instructions = Object.keys(ops).map((x) => x.toLowerCase());
const words = [
  ...keywords,
  '@!memory',
  '@!stack',
  'switch',
  'Self',
  'self',
  'heap',
  'panic',
  'assert',
  '@test',
];
// Lex independently so docs still work in unfinished buffers and modules
// which the current entry doesn't compile. Comments never enter ASM bodies.
type Headers = Map<string, Map<string, { line: number; col: number }>>;
const keywordDocs = new Map([
  ['static', 'A `static` has one storage location for the lifetime of the program. Its initializer must be constant. `static ptr: *Uint = &myStatic` stores the address of a static Uint, even one declared later. Reading its value in an initializer is not allowed.'],
  ['asm', 'In raw and inline asm, `mov a, myStatic` loads its address, `mov a, [myStatic]` reads a word and `mov [myStatic], a` writes one. Inline `asm(a = &myStatic)` passes the address. A raw `asm fn` receives its first argument word in A. Raw calls do not type check registers.\n\nIn a raw `asm fn`, use `call Foo::bar` or `call devices::Foo::bar`. For a method, put the `self` pointer in A. Raw calls require a standalone body. Inline `asm { ... }` blocks forbid `call`.'],
]);
const symbolCache = new WeakMap<Model, { version: number; items: SymbolInfo[]; headers: Headers; help: Map<string, string> }>();
const dependencyAliases = new WeakMap<Model, Record<string,string>>();
const references = new WeakMap<Model, Map<string, string>>();
export function symbols(model: Model): SymbolInfo[] {
  const version = model.getVersionId();
  const old = symbolCache.get(model);
  if (old?.version === version) return old.items;
  const items: SymbolInfo[] = [];
  const headers: Headers = new Map();
  const help = new Map<string, string>();
  if (model.getLanguageId() === 'emberasm') {
    model.getLinesContent().forEach((line, i) => {
      const m = line.match(/^\s*(?:@[\w:]+\s+([\w]+)|([\w]+):)/);
      if (!m) return;
      const name = m[2] || m[1];
      items.push({
        model,
        line: i + 1,
        col: m[0].lastIndexOf(name) + 1,
        name,
        kind: 'label',
        detail: line.trim(),
      });
    });
  } else {
    const text = model.getValue(),
      ts = symbolTokens(text);
    for (let i = 0; i < ts.length; i++) {
      const t = ts[i],
        kind = t.text;
      const doc = keywordDocs.get(kind);
      if (doc && t.kind === 'keyword') help.set(t.line + ':' + t.col, doc);
      if (
        t.kind !== 'keyword' ||
        !['fn', 'struct', 'enum', 'typealias', 'static', 'mod', 'let'].includes(kind)
      )
        continue;
      let j = i + 1;
      if (ts[j]?.text === 'mut') j++;
      if (kind === 'let' && ['(', '['].includes(ts[j]?.text)) {
        // Only binding names are in the brackets. Stop before any type or initializer.
        let depth = 0;
        for (let k = j; k < ts.length; k++) {
          const p = ts[k];
          if (p.text === '(' || p.text === '[') depth++;
          else if (p.text === ')' || p.text === ']') depth--;
          else if (p.kind === 'identifier' && p.text !== '_') {
            items.push({ model, line: p.line, col: p.col, name: p.text, kind, detail: 'let ' + p.text });
          } else if (p.text !== ',' && p.text !== '_') break;
          if (depth === 0) break;
        }
        continue;
      }
      let owner: string | undefined;
      if (kind === 'fn') {
        let k = j + 1;
        if (ts[k]?.text === '<') while (k < ts.length && !['(', '{', ';', '.'].includes(ts[k].text)) k++;
        if (ts[k]?.text === '.') {
          owner = ts[j].text;
          j = k + 1;
        }
      }
      const name = ts[j];
      if (name?.kind !== 'identifier') continue;
      const params = new Map<string, { line: number; col: number }>();
      if (['fn', 'struct', 'enum', 'typealias'].includes(kind)) {
        let depth = 0;
        for (let k = j + 1; k < ts.length; k++) {
          const p = ts[k];
          if (['{', ';', '=', '}'].includes(p.text) || (!depth && k > j + 1 && ts[k - 1].text !== '>')) break;
          if (p.text === '(' || p.text === '<') depth++;
          else if (p.text === ')' || p.text === '>') depth--;
          else if (p.text === '>>') depth -= 2;
          else if (depth === 1 && ['(', ',', '<'].includes(ts[k - 1].text) && p.kind === 'identifier')
            params.set(p.text, { line: p.line, col: p.col });
          if (depth <= 0 && p.text !== '>') break;
        }
      }
      if (params.size) headers.set(name.line + ':' + name.col, params);
      const start = declarationStart(ts, i);
      const head = text
        .slice(start.start, Math.max(name.end, start.start + 640))
        .split(kind === 'typealias' ? /[;\n]/ : /[;{\n]/)[0];
      const detail = (kind === 'fn' ? head.split('=')[0] : head).trim();
      items.push({
        model,
        line: name.line,
        col: name.col,
        name: name.text,
        kind,
        detail,
        docs: t.docs ?? start.docs,
        qualified: owner ? owner + '::' + name.text : undefined,
      });
    }
  }
  symbolCache.set(model, { version, items, headers, help });
  return items;
}

export function keywordHelp(model: Model, pos: M.IPosition) {
  const token = model.getWordAtPosition(pos);
  if (!token || !keywordDocs.has(token.word)) return;
  symbols(model);
  return symbolCache.get(model)?.help.get(pos.lineNumber + ':' + token.startColumn);
}

// Attach the resolver's paths (including renamed imports and re-exports)
// to the exact definition, never to a same-named item in another file.
export function projectSymbols(files: Map<string, Model>, entry: string, build?: Build) {
  const result: SymbolInfo[] = [];
  const locations = new Map<string, SymbolInfo>();
  for (const [path, model] of files) {
    references.set(model, new Map());
    dependencyAliases.delete(model);
    for (const s of symbols(model)) {
      const copy = { ...s, path };
      result.push(copy);
      locations.set(path + '#' + s.line + ':' + s.col, copy);
    }
  }
  if (!build) return result;
  for (const group of build.packageAliases ?? []) {
    for (const path of group.files) {
      const model = files.get(path);
      if (model) dependencyAliases.set(model, group.redirects);
    }
  }
  const original = (at: Span) => {
    const span = sourceSpan(build, at);
    return { ...span, path: span.file && span.file !== ENTRY ? span.file : entry };
  };
  // Use checked receiver types to distinguish identically named methods
  // and fields. Fall back to source names while a file is being edited.
  const types = build.analysis?.types;
  if (types)
    for (const n of types.keys()) {
      const field = n.kind === 'Field' && n.field;
      if (!field && n.kind !== 'Name') continue;
      const owner = field && types.get(n.children[0])?.name.replace(/^\*+|<.*>/g, '');
      const key = owner ? owner + '::' + n.text : n.text;
      if (!key.includes('::')) continue;
      const at = original(field || n),
        model = files.get(at.path);
      if (model) references.get(model)?.set(at.line + ':' + at.col, key);
    }
  for (const [key, span] of Object.entries(build.definitions)) {
    const { path, line, col } = original(span);
    const s = locations.get(path + '#' + line + ':' + col);
    if (!s) continue;
    const name = key.split('::').pop()!;
    if (name !== s.name) result.push({ ...s, declName: s.name, name, qualified: key, aliases: [] });
    else if (!s.qualified) s.qualified = key;
    else (s.aliases ??= []).push(key);
  }
  function member(n: Tree, owner: string) {
    const { path, line, col } = original(n),
      model = files.get(path);
    const qualified = owner + '::' + n.text;
    if (model && (n.kind === 'Member' || n.kind === 'Variant') && !/^\d+$/.test(n.text)) {
      result.push({
        model,
        name: n.text,
        path,
        line,
        col,
        kind: n.kind,
        docs: n.docs,
        qualified,
        detail: model
          .getLineContent(line)
          .slice(col - 1)
          .split(/[,}]/)[0]
          .trim(),
      });
    }
    for (const c of n.children) member(c, qualified);
  }
  for (const n of build.ast?.children ?? []) {
    if (n.kind === 'Struct' || n.kind === 'Enum') for (const c of n.children) member(c, n.text);
    if (n.kind === 'Function' && n.text.includes('::')) {
      const { path, line } = original(n);
      const s = result.find(
        (s) => s.path === path && s.line === line && s.kind === 'fn' && n.text.endsWith('::' + s.name),
      );
      if (s) s.qualified = n.text.replace(/<[^>]*>/g, '');
    }
  }
  return result;
}
function qualifier(model: Model, line: number, start: number) {
  const prefix = model
    .getLineContent(line)
    .slice(0, start - 1)
    .match(/(?:\w+::)+$/)?.[0];
  if (!prefix) return;
  const alias = prefix.slice(0, prefix.indexOf('::'));
  const names = dependencyAliases.get(model);
  return names && Object.hasOwn(names, alias) ? names[alias] + prefix.slice(alias.length) : prefix;
}
function matches(s: SymbolInfo, prefix: string) {
  return [s.qualified, ...(s.aliases ?? [])].some(
    (q) => q === prefix + s.name || q?.endsWith('::' + prefix + s.name),
  );
}
const labelFor = (s: SymbolInfo) => s.aliases?.[0] ?? s.qualified;
const docCommand = 'ember.openDocumentationTarget';
type Target = Pick<SymbolInfo, 'model' | 'line' | 'col'>;

// Parameters and type parameters are private to the declaration. Keep them
// out of global completion results, including for the bundled library.
function parameter(s: SymbolInfo, name: string): Target | undefined {
  const { model } = s;
  symbols(model);
  const header = symbolCache.get(model)?.headers.get(s.line + ':' + s.col);
  const at = header?.get(name);
  if (at) return { model, ...at };
}

function reference(index: SymbolInfo[], s: SymbolInfo, ref: string): Target | undefined {
  const path = ref.replace(/<[^>]+>/g, '').replaceAll('.', '::');
  const parts = path.split('::');
  const local = parameter(s, parts[0]);
  if (local && parts.length === 1) return local;
  const name = parts.at(-1)!;
  const defs = index.filter((item) => item.name === name && item.kind !== 'let' && item.kind !== 'label');
  const sameFile = defs.filter((item) => item.model === s.model);
  const scope = (s.qualified ?? '').split('::');
  if (parts[0] === 'self' || parts[0] === 'Self') {
    const member = defs.find((d) => hasPath(d, [...scope.slice(0, -1), ...parts.slice(1)].join('::')));
    if (member) return member;
  }
  while (scope.length) {
    const key = [...scope, ...parts].join('::');
    const match = defs.find((d) => hasPath(d, key));
    if (match) return match;
    scope.pop();
  }
  if (parts.length > 1) {
    const full = defs.find((d) => hasPath(d, path)) ?? defs.find((d) => d.qualified?.endsWith('::' + path));
    if (full) return full;
    // A built-in property like src.size has no separate declaration.
    if (local) return local;
    if (parts[0] === 'self' || parts[0] === 'Self') return sameFile[0];
    return;
  }
  return sameFile.length === 1
    ? sameFile[0]
    : (defs.find((d) => hasPath(d, name)) ?? (defs.length === 1 ? defs[0] : undefined));
}

// Only the command below is enabled. It accepts a position in an already
// indexed model, never a URL, path, editor action or arbitrary command.
export function documentation(index: SymbolInfo[], s: SymbolInfo): M.IMarkdownString {
  const source = s.docs ?? '';
  const value = source.replace(
    /(`{3,}|~{3,})[\s\S]*?(?:\1|$)|(`{1,2})[^\n]*?\2|\\.|!\[|\[([a-zA-Z_]\w*(?:<[\w, ]+>)?(?:(?:::|\.)\w+(?:<[\w, ]+>)?)*)\](?![(:])/g,
    (raw, _fence, _inline, ref: string | undefined) => {
      if (raw === '![') return '\\![';
      if (!ref) return raw;
      const t = reference(index, s, ref);
      if (!t) return raw;
      const args = encodeURIComponent(JSON.stringify([t.model.id, t.line, t.col]));
      return '[' + ref + '](command:' + docCommand + '?' + args + ')';
    },
  );
  return {
    value,
    isTrusted: { enabledCommands: [docCommand] },
    supportHtml: false,
    supportThemeIcons: false,
  };
}
function hasPath(s: SymbolInfo, key: string) {
  return s.qualified === key || s.aliases?.includes(key);
}
function docFor(index: SymbolInfo[], s: SymbolInfo) {
  const md = documentation(index, s);
  const value = [labelFor(s), md.value, s.path && '`' + libraryName(s.path).replaceAll('`', '') + ':' + s.line + '`']
    .filter(Boolean)
    .join('\n\n');
  return { ...md, value };
}

export function definition(index: SymbolInfo[], model: Model, pos: M.IPosition) {
  const id = model.getLanguageId();
  const asm = id === 'emberasm';
  const token = model.getWordAtPosition(pos);
  if (!token) return;
  const word = token.word;
  const prefix = !asm && qualifier(model, pos.lineNumber, token.startColumn);
  const defs = index
    .filter((s) => s.model.getLanguageId() === id)
    .filter((s) => (asm ? s.name.toLowerCase() === word.toLowerCase() : s.name === word));
  const resolved = references.get(model)?.get(pos.lineNumber + ':' + token.startColumn);
  if (resolved) {
    const found = defs.find((s) => hasPath(s, resolved));
    if (found) return found;
  }
  if (prefix) {
    const match = defs.find((s) => hasPath(s, prefix + word)) ?? defs.find((s) => matches(s, prefix));
    if (match || prefix.startsWith('std::')) return match;
  }
  const local = defs.filter((s) => s.model === model && !s.declName && s.line <= pos.lineNumber).at(-1);
  return (
    local ??
    defs.find((s) => s.qualified === word || s.aliases?.includes(word)) ??
    defs.find((s) => !s.qualified) ??
    defs.find((s) => s.aliases?.length) ??
    defs[0]
  );
}

export function registerLanguages(
  m: typeof M,
  index: () => SymbolInfo[],
  open: (model: Model, line: number, col: number) => void,
) {
  m.editor.registerCommand(docCommand, (_, id, line, col) => {
    const model = index().find((s) => s.model.id === id)?.model;
    if (
      model &&
      Number.isInteger(line) &&
      Number.isInteger(col) &&
      line > 0 &&
      line <= model.getLineCount() &&
      col > 0 &&
      col <= model.getLineMaxColumn(line)
    )
      open(model, line, col);
  });
  m.editor.defineTheme('ember-coal', {
    base: 'vs-dark',
    inherit: true,
    rules: [
      ['keyword', 'F192AC'],
      ['type', 'E9C383'],
      ['call', '80C6FF'],
      ['identifier', 'DBDFE9'],
      ['number', 'C6A1FF'],
      ['string', '9DDBB3'],
      ['comment', '8691A6'],
      ['comment.doc', '84C4AC'],
      ['operator', '89D8D0'],
      ['register', 'F9BF89'],
      ['directive', 'D0A6F6'],
      ['label', '82D9BF'],
      ['instruction', '88C7FF'],
    ].map(([token, foreground]) => ({ token, foreground })),
    colors: {
      'editor.background': '#13161D',
      'editor.foreground': '#DBDFE9',
      'editorLineNumber.foreground': '#677389',
      'editorLineNumber.activeForeground': '#E6EAF2',
      'editorCursor.foreground': '#FF9366',
      'editor.lineHighlightBackground': '#1D222D',
      'editor.selectionBackground': '#374562',
      'editorIndentGuide.background1': '#292F3B',
      'editorGutter.background': '#13161D',
      'editorWidget.background': '#1C202A',
      'editorError.foreground': '#FF737C',
      focusBorder: '#EF875B',
    },
  });
  const literals: M.languages.IMonarchLanguageRule[] = [
    [/"(?:[^"\\]|\\.)*"?|'(?:[^'\\]|\\.)*'?/, 'string'],
    [/\b(?:0[xX][\da-fA-F]+|0[bB][10]+|\d+)\b/, 'number'],
  ];
  const assembly: M.languages.IMonarchLanguageRule[] = [
    [/;.*/, 'comment'],
    ...literals,
    [/@[\w:]+|%\w+/, 'directive'],
    [/\w+(?=:)/, 'label'],
    [
      /[a-zA-Z_]\w*/,
      { cases: { '@instructions': 'instruction', '@regs': 'register', '@default': 'identifier' } },
    ],
    [/[+\-#]/, 'operator'],
  ];
  const instructionCases = [...instructions, ...instructions.map((x) => x.toUpperCase())];
  for (const id of ['ember', 'emberasm']) {
    const asm = id === 'emberasm';
    m.languages.register({ id, extensions: asm ? ['.asm', '.emberasm', '.s'] : ['.mbr', '.ember'] });
    m.languages.setLanguageConfiguration(id, {
      comments: { lineComment: asm ? ';' : '//' },
      onEnterRules: asm
        ? []
        : [
            {
              beforeText: /^\s*\/\/\/(?!\/)\s*\S.*$/,
              action: { indentAction: m.languages.IndentAction.None, appendText: '/// ' },
            },
          ],
      brackets: [
        ['{', '}'],
        ['(', ')'],
        ['[', ']'],
      ],
      autoClosingPairs: ['{}', '()', '[]', '""', "''"].map((x) => ({ open: x[0], close: x[1] })),
      indentationRules: { increaseIndentPattern: /\{\s*$/, decreaseIndentPattern: /^\s*\}/ },
    });
    const code: M.languages.IMonarchLanguageRule[] = [
      [/^\s*\/\/\/(?!\/).*/, 'comment.doc'],
      [/\/\/.*/, 'comment'],
      [/(@!|!@)\w+/, 'directive'],
      ...literals,
      [/\basm\b/, { token: 'keyword', next: '@header' }],
      [/[A-Z]\w*/, 'type'],
      [/[a-zA-Z_]\w*(?=\s*(?:<[^>]*>)?\()/, { cases: { '@keywords': 'keyword', '@default': 'call' } }],
      [/[a-zA-Z_]\w*/, { cases: { '@keywords': 'keyword', '@default': 'identifier' } }],
      [/[+\-*/%!=<>&|^\\]+/, 'operator'],
    ];
    m.languages.setMonarchTokensProvider(id, {
      keywords: [...keywords, 'switch', 'self'],
      instructions: instructionCases,
      regs: registers.flatMap((x) => [x.toLowerCase(), x.toUpperCase()]),
      ignoreCase: asm,
      tokenizer: asm
        ? { root: assembly }
        : {
            root: code,
            header: [[/\{/, { token: 'delimiter', switchTo: '@inline' }], { include: '@root' }],
            inline: [[/\}/, { token: 'delimiter', next: '@pop' }], ...assembly],
          },
    });
    const Kind = m.languages.CompletionItemKind;
    const pool = () => index().filter((s) => s.model.getLanguageId() === id);
    const lookup = (model: Model, pos: M.Position) => definition(index(), model, pos);
    const details = new WeakMap<M.languages.CompletionItem, SymbolInfo>();
    m.languages.registerCompletionItemProvider(id, {
      resolveCompletionItem(item) {
        const s = details.get(item);
        if (s) item.documentation = docFor(index(), s);
        return item;
      },
      triggerCharacters: asm ? ['@', '%'] : ['.', ':'],
      provideCompletionItems(model, pos) {
        const w = model.getWordUntilPosition(pos);
        const start =
          asm && model.getLineContent(pos.lineNumber)[w.startColumn - 2] === '@'
            ? w.startColumn - 1
            : w.startColumn;
        const range = new m.Range(pos.lineNumber, start, pos.lineNumber, pos.column);
        const suggestions: M.languages.CompletionItem[] = [];
        const used = new Set<string>();
        function add(
          label: string,
          kind: M.languages.CompletionItemKind,
          detail: string,
          insertText = label,
          source?: SymbolInfo,
        ) {
          if (used.has(label)) return;
          used.add(label);
          suggestions.push({
            label,
            kind,
            detail,
            insertText,
            range,
            insertTextRules:
              label === insertText ? undefined : m.languages.CompletionItemInsertTextRule.InsertAsSnippet,
          });
          if (source) details.set(suggestions[suggestions.length - 1], source);
        }
        const prefix = !asm && qualifier(model, pos.lineNumber, w.startColumn);
        const candidates = pool();
        const scoped = prefix ? candidates.filter((s) => matches(s, prefix)) : [];
        const restricted = scoped.length > 0 || (prefix && prefix.startsWith('std::'));
        // Prefer explicit imports to unrelated same-named project symbols.
        const ordered = restricted
          ? scoped
          : [...candidates.filter((s) => hasPath(s, s.name)), ...candidates];
        for (const s of ordered) {
          const kind =
            s.kind === 'fn'
              ? Kind.Function
              : s.kind === 'mod'
                ? Kind.Module
                : s.kind === 'struct'
                  ? Kind.Struct
                  : s.kind === 'enum'
                    ? Kind.Enum
                    : Kind.Variable;
          add(s.name, kind, s.detail, s.name, s.docs || s.qualified ? s : undefined);
        }
        if (restricted) return { suggestions };
        if (!asm) {
          add('fn', Kind.Snippet, 'Declare a function', 'fn ${1:name}(${2}) {\n  $0\n}');
          add('let', Kind.Snippet, 'Bind a variable', 'let ${1:name} = $0');
          add('while', Kind.Snippet, 'Loop while true', 'while ${1:condition} {\n  $0\n}');
          add('if', Kind.Snippet, 'Conditional', 'if ${1:condition} {\n  $0\n}');
          add('asm', Kind.Snippet, 'Inline EmberASM', 'asm {\n  $0\n}');
        }
        for (const word of asm ? [...instructions, ...registers, ...directives] : words)
          add(word, Kind.Keyword, asm ? 'EmberASM' : 'Ember');
        return { suggestions };
      },
    });
    m.languages.registerHoverProvider(id, {
      provideHover(model, pos) {
        const help = keywordHelp(model, pos);
        if (help) return { contents: [{ value: help }] };
        const s = lookup(model, pos);
        if (s)
          return {
            contents: [
              { value: '\`\`\`' + id + '\n' + s.detail + '\n\`\`\`' },
              ...(s.qualified ? [{ value: '`' + labelFor(s) + '`' }] : []),
              ...(s.docs ? [documentation(index(), s)] : []),
              { value: '`' + (s.path ? libraryName(s.path) : s.model.uri.path).replaceAll('`', '') + ' · ' + s.line + '`' },
            ],
          };
      },
    });
    m.languages.registerDefinitionProvider(id, {
      provideDefinition(model, pos) {
        const s = lookup(model, pos);
        if (s)
          return {
            uri: s.model.uri,
            range: new m.Range(s.line, s.col, s.line, s.col + (s.declName ?? s.name).length),
          };
      },
    });
    m.languages.registerDocumentSymbolProvider(id, {
      provideDocumentSymbols(model) {
        return symbols(model).map((s) => {
          const range = new m.Range(s.line, s.col, s.line, s.col + s.name.length);
          return {
            name: s.name,
            detail: s.detail,
            kind: s.kind === 'fn' ? m.languages.SymbolKind.Function : m.languages.SymbolKind.Variable,
            tags: [],
            range,
            selectionRange: range,
          };
        });
      },
    });
  }
  m.editor.registerEditorOpener({
    openCodeEditor(_editor, uri, sel) {
      const model = m.editor.getModel(uri);
      if (!model) return false;
      open(
        model,
        sel && 'startLineNumber' in sel ? sel.startLineNumber : (sel?.lineNumber ?? 1),
        sel && 'startColumn' in sel ? sel.startColumn : (sel?.column ?? 1),
      );
      return true;
    },
  });
}
