export interface Member { name: string; type: Ty; offset: number }
export interface Shape {
  name: string;
  form: 'unit' | 'tuple' | 'fields';
  fields: Member[];
  tag?: number;
}
export function tuple(items: Ty[]) {
  if (items.reduce((n,t)=>n+t.name.length,0)>4096) throw new Error('Tuple type grows too large');
  const t = new Ty('('+items.join(', ')+(items.length === 1 ? ',' : '')+')','tuple');
  t.shapes.push({name:'',form:'tuple',fields:items.map((type,i)=>({name:String(i),type,offset:0}))});
  return t;
}

// size counts ABI word slots. bytes counts actual storage, including packed array elements.
export class Ty {
  constructor(readonly name: string, readonly kind: string = name,
    private readonly slots = 1, readonly element?: Ty, readonly length?: number,
    readonly args?: Ty[], readonly result?: Ty) {}
  toString() { return this.name; }
  params: Ty[] = [];
  base?: Ty;
  typeArgs: Ty[] = [];
  private readonly variants: Shape[] = [];
  private readonly instances = new Map<string,Ty>();
  private depth = 0;
  get shapes(): Shape[] {
    if (this.base && !this.variants.length) {
      const map = new Map(this.base.params.map((p,i)=>[p,this.typeArgs[i]]));
      for (const shape of this.base.shapes)
        this.variants.push({...shape,fields:shape.fields.map(f=>({...f,type:substitute(f.type,map)}))});
    }
    return this.variants;
  }
  apply(args: Ty[]) {
    const name = this.name+'<'+args.join(', ')+'>';
    if (name.length > 4096) throw new Error('Generic record type grows too large');
    const symbolic = args.some(t=>t.symbolic);
    const existing = !symbolic && this.instances.get(name);
    if (existing) return existing;
    const t = new Ty(name,this.kind);
    t.base = this;
    t.typeArgs = args;
    if (!symbolic) this.instances.set(name,t);
    return t;
  }
  get specializations() { return [...this.instances.values()].filter(t=>t.words !== undefined); }
  private words?: number;
  private sizing = false;
  get record() { return this.kind === 'struct' || this.kind === 'enum' || this.kind === 'tuple'; }
  get aggregate() { return this.record || this.array; }
  get valueType(): boolean { return this !== UNIT && this !== NEVER; }
  // Layout waits until all declarations are parsed. Pointers and slices
  // have fixed widths, so they break cycles between named types.
  get size(): number {
    if (this.array) return Math.ceil(this.bytes/4);
    if (!this.record) return this.slots;
    if (this.words !== undefined) return this.words;
    if (this.sizing) throw new Error('Recursive value type '+this.name+' needs a pointer or slice');
    if (this.base && this.base.depth >= 64) throw new Error('Recursive generic type '+this.base+' needs a pointer or slice');
    if (this.base) this.base.depth++;
    this.sizing = true;
    try {
      let largest = 0;
      for (const shape of this.shapes) {
        let words = this.kind === 'enum' ? 1 : 0;
        for (const field of shape.fields) {
          field.offset = words*4;
          words += field.type.size;
        }
        largest = Math.max(largest,words);
      }
      return this.words = largest;
    } finally { this.sizing = false; if (this.base) this.base.depth--; }
  }
  get symbolic(): boolean {
    return this.kind === 'parameter' || this.params.length > 0 || this.typeArgs.some(t=>t.symbolic) ||
      !!this.element?.symbolic || !!this.args?.some(t=>t.symbolic) || !!this.result?.symbolic ||
      (this.kind === 'tuple' && this.shapes[0].fields.some(f=>f.type.symbolic));
  }
  get numeric() { return this === UINT || this === INT || this === BYTE; }
  get pointer() { return this.kind === 'pointer'; }
  get slice() { return this.kind === 'slice'; }
  get array() { return this.kind === 'array'; }
  get callable() { return this.kind === 'function'; }
  get narrow() { return this === CHAR || this === BOOL || this === BYTE; }
  get bytes(): number { return this.array ? this.stride*this.length! : this.narrow ? 1 : this.size*4; }
  get stride(): number { return this.element!.bytes; }
  get packed(): boolean { return this.array ? this.element!.packed : this.narrow; }
  same(other: Ty) { return this.name === other.name; }
}
export const BYTE = new Ty('byte'), UINT = new Ty('uint'), INT = new Ty('int'), BOOL = new Ty('bool'), CHAR = new Ty('char');
export const UNIT = new Ty('()', 'unit', 0), NEVER = new Ty('!', 'never', 0);
export const primitives = new Map([UINT,BYTE,INT,BOOL,CHAR].map(t => [t.name,t]));
export function pointer(t: Ty) { return new Ty('*' + t,'pointer',1,t); }
export function slice(t: Ty) { return new Ty('&[' + t + ']','slice',2,t); }
export function array(t: Ty, count: number) {
  return new Ty('[' + t + '; ' + count + ']','array',0,t,count);
}
export function signature(args: Ty[], result: Ty) {
  return new Ty('(' + args.join(', ') + ') -> ' + result,'function',1,undefined,undefined,args,result);
}
// Preserve nominal types and rebuild only the parts containing parameters.
export function substitute(t: Ty, map: Map<Ty,Ty>): Ty {
  if (map.has(t)) return map.get(t)!;
  if (!t.symbolic) return t;
  const resolve = (arg: Ty) => substitute(arg,map);
  if (t.base) return t.base.apply(t.typeArgs.map(resolve));
  if (t.kind === 'tuple') return tuple(t.shapes[0].fields.map(f=>resolve(f.type)));
  if (t.callable) {
    const args = t.args!.map(resolve), result = resolve(t.result!);
    if (args.reduce((sum,a)=>sum+a.name.length,result.name.length) > 4096)
      throw new Error('Generic function type grows too large');
    return signature(args,result);
  }
  if (t.pointer) return pointer(resolve(t.element!));
  if (t.slice) return slice(resolve(t.element!));
  if (t.array) return array(resolve(t.element!),t.length!);
  return t;
}

// Explicit casts are directional. Never infer a path through intermediate types.
const scalarCasts = new Map<Ty,readonly Ty[]>([
  [BOOL, [UINT, INT, BYTE]],
  [BYTE, [UINT, INT, CHAR, BOOL]],
  [CHAR, [BYTE, UINT, INT]],
  [INT,  [UINT, BYTE, CHAR, BOOL]],
  [UINT, [INT, BYTE, CHAR, BOOL]],
]);

export function canCast(from: Ty, to: Ty): boolean {
  if (from.pointer) return to === UINT || to.pointer;
  if (from.array || from.slice) return to.pointer && from.element!.same(to.element!);
  if (to.pointer) return from === UINT;
  return scalarCasts.get(from)?.includes(to) ?? false;
}

export function displayWord(t: Ty, word: number) {
  if (t === INT) return String(word | 0);
  if (t === BOOL) return word ? 'true' : 'false';
  if (t === CHAR) {
    const n = word & 127;
    const ch = n === 0 ? '\\0' : n === 10 ? '\\n' : n === 9 ? '\\t' :
      n >= 32 && n < 127 ? String.fromCharCode(n) : '\\x' + n.toString(16).padStart(2,'0');
    return "'" + ch + "' (" + n + ")";
  }
  return String(word >>> 0);
}
