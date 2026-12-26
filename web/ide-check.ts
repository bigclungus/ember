// Dedicated worker: scratch builds cannot touch a running debugger or fetch libraries.
import { compile } from './compiler.js';
import { assemble } from './assembler.js';
self.onmessage = (event: MessageEvent<{ entry?: string; source: string; language: string; files: [string, string][] }>) => {
  const { source, language, files } = event.data;
  let result = '';
  try {
    if (/asm/i.test(language)) {
      const program = assemble(source);
      result = 'Assembled ' + program.words.length + ' words';
    } else {
      const b = compile(source, new Map(files), undefined, event.data.entry);
      result = b.missing
        ? 'Dependency unavailable in scratch build'
        : b.diagnostics.length
          ? b.diagnostics
              .slice(0, 8)
              .map((d) => d.message)
              .join('\n')
          : 'Compiled. EmberASM excerpt\n' + (b.assembly ?? '').slice(0, 3000);
    }
  } catch (e) {
    result = String(e);
  }
  postMessage(result.slice(0, 4000));
};
// Wait for WebAssembly instantiation before accepting the first message.
postMessage(null);
