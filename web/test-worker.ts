import { Op, request } from './toolchain.js';

export type TestLocation = { at: { line: number; col: number }; file?: string; reason: string };
export interface TestReport {
  missing?: string;
  diagnostics: TestLocation[];
  cases: { name: string; location: TestLocation; failure?: TestLocation }[];
}

self.onmessage = ({data}) => {
  const result = request<TestReport>(Op.Test, JSON.stringify(data.input), Number(!!data.library));
  self.postMessage(result);
};
// toolchain.js loads WASM asynchronously before this handler is installed.
self.postMessage(null);
