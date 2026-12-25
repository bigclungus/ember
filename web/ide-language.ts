import type * as M from 'monaco-editor';
import { ops, registers } from './assembler.js';
import { keywords } from './language.js';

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
  docs?: string;
  path?: string;
};
const directives = [
  '@pp:define',
  '@conf:stack',
  '@asm:push',
  '@asm:pop',
  '@asm:data',
  '@asm:byte',
  '@asm:address',
  '@io:lamp',
  '@io:switch',
  '@io:textin',
  '@io:textout',
];
const instructions = Object.keys(ops).map((x) => x.toLowerCase());
const words = [
  ...keywords,
  'switch',
  'Self',
  'self',
  'Lamp',
  'Switch',
  'TextIn',
  'TextOut',
  'textIn',
  'textOut',
  'heap',
  'panic',
];
export function symbols(model: Model): SymbolInfo[] {
  const asm = model.getLanguageId() === 'emberasm';
  const result: SymbolInfo[] = [];
  model.getLinesContent().forEach((line, i) => {
    const m = asm
      ? line.match(/^\s*(?:@[\w:]+\s+([\w]+)|([\w]+):)/)
      : line.match(
          /^\s*(?:(?:infix|asm)\s+)*(fn|struct|enum|typealias|mod|static|io|let)\s+(?:mut\s+)?(?:[\w<>]+\.)?(\w+)/,
        );
    if (!m) return;
    const name = m[2] || m[1];
    result.push({
      model,
      line: i + 1,
      col: m[0].lastIndexOf(name) + 1,
      name,
      kind: asm ? 'label' : m[1],
      detail: line.trim().split('{')[0].trim(),
    });
  });
  return result;
}

function qualifier(model: Model, line: number, start: number) {
  return model.getLineContent(line).slice(0, start - 1).match(/(?:\w+::)+$/)?.[0];
}
function matches(s: SymbolInfo, prefix: string) {
  return [s.qualified, ...(s.aliases ?? [])].some(q =>
    q === prefix + s.name || q?.endsWith('::' + prefix + s.name));
}
const labelFor = (s: SymbolInfo) => s.aliases?.[0] ?? s.qualified;
const docFor = (s: SymbolInfo) => [labelFor(s), s.docs, s.path && s.path + ':' + s.line]
  .filter(Boolean).join('\n\n');

export function definition(index: SymbolInfo[], model: Model, pos: M.IPosition) {
  const id = model.getLanguageId();
  const asm = id === 'emberasm';
  const token = model.getWordAtPosition(pos);
  if (!token) return;
  const word = token.word;
  const prefix = !asm && qualifier(model, pos.lineNumber, token.startColumn);
  const defs = index.filter(s => s.model.getLanguageId() === id).filter((s) =>
    asm ? s.name.toLowerCase() === word.toLowerCase() : s.name === word,
  );
  if (prefix) {
    const match = defs.find(s => matches(s, prefix));
    if (match || prefix.startsWith('std::')) return match;
  }
  const local = defs.filter(s => s.model === model && s.line <= pos.lineNumber).at(-1);
  return local ?? defs.find(s => !s.qualified) ?? defs.find(s => s.aliases?.length) ?? defs[0];
}

export function registerLanguages(
  m: typeof M,
  index: () => SymbolInfo[],
  open: (model: Model, line: number, col: number) => void,
) {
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
      brackets: [
        ['{', '}'],
        ['(', ')'],
        ['[', ']'],
      ],
      autoClosingPairs: ['{}', '()', '[]', '""', "''"].map((x) => ({ open: x[0], close: x[1] })),
      indentationRules: { increaseIndentPattern: /\{\s*$/, decreaseIndentPattern: /^\s*\}/ },
    });
    const code: M.languages.IMonarchLanguageRule[] = [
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
    m.languages.registerCompletionItemProvider(id, {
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
          documentation?: string,
        ) {
          if (used.has(label)) return;
          used.add(label);
          suggestions.push({
            label,
            kind,
            detail,
            documentation,
            insertText,
            range,
            insertTextRules:
              label === insertText ? undefined : m.languages.CompletionItemInsertTextRule.InsertAsSnippet,
          });
        }
        const prefix = !asm && qualifier(model, pos.lineNumber, w.startColumn);
        const candidates = pool();
        const scoped = prefix ? candidates.filter(s => matches(s, prefix)) : [];
        const restricted = scoped.length > 0 || (prefix && prefix.startsWith('std::'));
        for (const s of restricted ? scoped : candidates) {
          const kind = s.kind === 'fn' ? Kind.Function : s.kind === 'mod' ? Kind.Module :
            s.kind === 'struct' ? Kind.Struct : s.kind === 'enum' ? Kind.Enum : Kind.Variable;
          add(s.name, kind, s.detail, s.name, s.qualified ? docFor(s) : undefined);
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
        const s = lookup(model, pos);
        if (s)
          return {
            contents: [
              { value: '\`\`\`' + id + '\n' + s.detail + '\n\`\`\`' },
              ...(s.qualified ? [{ value: '`' + labelFor(s) + '`' }] : []),
              ...(s.docs ? [{ value: s.docs }] : []),
              { value: (s.path ?? s.model.uri.path) + ' · ' + s.line },
            ],
          };
      },
    });
    m.languages.registerDefinitionProvider(id, {
      provideDefinition(model, pos) {
        const s = lookup(model, pos);
        if (s) return { uri: s.model.uri, range: new m.Range(s.line, s.col, s.line, s.col + s.name.length) };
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
