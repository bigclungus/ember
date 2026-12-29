import { prepare } from '../ide/hardware/host.js';
import type { Board } from '../web/board.js';
import { asmExample } from '../web/board-example.js';
import { counterDemo, transpileDevice } from '../web/sdk-loader.js';
import { demo720 } from '../web/text720.js';

type Files = Record<string, string>;
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

// The same GPUI code edits the board on both platforms. Use the desktop SDK
// bridge for template expansion, address allocation and wiring validation.
export const hardware = {
  prepare(data: string) {
    try {
      const [board, paths, name]: [Board | null, string[], string] = JSON.parse(data);
      return prepare(board ? JSON.stringify(board) : '', paths, name, 0, 0);
    } catch (error) { return message(error); }
  },

  example(kind: string) {
    return kind === 'Text720' ? demo720() : kind === 'Counter' ? counterDemo(0xe0000) : asmExample;
  },

  async validate(data: string) {
    try {
      const [raw, files]: [Board, Files] = JSON.parse(data);
      const paths = Object.keys(files).map(path => '/' + path);
      const [board, generated]: [Board, Files] = JSON.parse(prepare(JSON.stringify(raw), paths, '', 0, 0));
      const sources = new Set(board.nodes?.map(node => node.source));
      if (sources.size) {
        const url = new URL('../sdk-typescript.js', import.meta.url);
        url.search = new URL(import.meta.url).search;
        const ts = (await import(url.href)).default;
        for (const path of sources) {
          const text = files[path.slice(1)] ?? generated[path];
          if (typeof text !== 'string') throw Error('Missing workspace peripheral ' + path);
          transpileDevice(ts, path, text);
        }
      }
      return '';
    } catch (error) { return message(error); }
  },
};
