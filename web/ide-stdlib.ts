export type StdSymbol = {
  name: string;
  qualified: string;
  aliases: string[];
  kind: string;
  detail: string;
  docs: string;
  line: number;
  col: number;
};
export type StdFile = { path: string; source: string; symbols: StdSymbol[] };
export type StdLibrary = { revision: string; files: StdFile[] };
