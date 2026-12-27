export interface Member { name: string; type: Ty; offset: number }
export interface Shape {
  name: string;
  form: 'unit' | 'tuple' | 'fields';
  fields: Member[];
  tag?: number;
}
export function displayWord(t: Ty, word: number) {
  if (t.kind === "()") return "()";
  if (t.kind === "word") return '0x' + (word >>> 0).toString(16).toUpperCase().padStart(8, '0');
  if (t.kind === "int") return String(word | 0);
  if (t.kind === "bool") return word ? 'true' : 'false';
  if (t.kind === "char") {
    const n = word & 127;
    const ch = n === 0 ? '\\0' : n === 10 ? '\\n' : n === 9 ? '\\t' :
      n >= 32 && n < 127 ? String.fromCharCode(n) : '\\x' + n.toString(16).padStart(2,'0');
    return "'" + ch + "' (" + n + ")";
  }
  return String(word >>> 0);
}
// Read-only inspector view. Storage sizes, field offsets and concrete
// specializations are populated by the Rust compiler.
interface Niche { payload: number; empty: [number, number][] }
export class Ty {
  niche?: Niche;
  variantIndex(bits: number) {
    if (this.kind !== 'enum') return 0;
    if (!this.niche) return bits;
    return this.niche.empty.find(([pattern]) => bits === pattern)?.[1] ?? this.niche.payload;
  }
  constructor(readonly name: string, readonly kind: string, readonly bytes: number,
    readonly size: number, readonly length: number, readonly params: string[]) {}
  element?: Ty;
  shapes: Shape[] = [];
  specializations: Ty[] = [];
  toString() { return this.name; }
  get record() { return ['struct','enum','tuple'].includes(this.kind); }
  get narrow() { return this.bytes === 1; }
  get callable() { return this.kind === 'function'; }
  get array() { return this.kind === 'array'; }
  get slice() { return this.kind === 'slice'; }
  get aggregate() { return this.record || this.array; }
  get stride() { return this.element!.bytes; }
}

export interface WireType {
  niche?: Niche;
  name:string; kind:string; bytes:number; size:number; length:number; params:string[];
  element:string; base:string; ready:boolean;
  shapes:{name:string; form:Shape['form']; tag:number|null; fields:{name:string;ty:string;offset:number}[]}[];
}
export function inspectorTypes(data: Record<string, WireType>) {
  const types = new Map<string, Ty>();
  for (const [key,t] of Object.entries(data))
    types.set(key,new Ty(t.name,t.kind,t.bytes,t.size,t.length,t.params));
  for (const [key,t] of Object.entries(data)) {
    const view = types.get(key)!;
    view.niche = t.niche;
    view.element = types.get(t.element);
    view.shapes = t.shapes.map(s=>({...s,tag:s.tag ?? undefined,
      fields:s.fields.map(f=>({...f,type:types.get(f.ty)!}))}));
    if (t.ready && t.base) types.get(t.base)!.specializations.push(view);
  }
  return types;
}
