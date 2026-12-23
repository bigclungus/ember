import { STACK_BOTTOM } from './cpu.js';
import { Diagnostic, type Tree } from './language.js';
import { Ty, canCast, BYTE, UINT, INT, BOOL, CHAR, UNIT, NEVER, array, pointer, slice, signature } from './types.js';

export interface Binding {
  node: Tree;
  type: Ty;
  scope: Tree;
  offset: number;
  from: number;
  until: number;
}
export interface FunctionInfo {
  node: Tree;
  label: string;
  template?: Tree;
  sites: Tree[];
  depth: number;
  variables: Binding[];
  type: Ty;
  slots: number;
  entry: number;
  frame: number;
  exit: number;
  end: number;
}
export interface Port {
  node: Tree;
  address: number;
  width: number;
  handler?: FunctionInfo;
}
export const builtins = new Map([
  ['alloc',signature([UINT],slice(BYTE))], ['free',signature([slice(BYTE)],UNIT)],
]);
// Each instance needs its own nodes. Types, frame offsets, labels and
// lifetimes are keyed by node identity, while spans still point to the source.
function instantiate(template: Tree, args: Ty[], name: string) {
  const substitutions = new Map(template.typeParams!.map((param,i)=>[param,args[i]]));
  function resolve(t: Ty, at: Tree): Ty {
    const actual = substitutions.get(t);
    if (actual) return actual;
    if (t.callable) {
      const params = t.args!.map(arg=>resolve(arg,at));
      const result = resolve(t.result!,at);
      if (params.reduce((sum,a)=>sum+a.name.length,result.name.length) > 4096)
        throw new Diagnostic(at,'Generic function type grows too large');
      return signature(params,result);
    }
    if (!t.element) return t;
    const elem = resolve(t.element,at);
    if (t.pointer) return pointer(elem);
    if (t.slice) return slice(elem);
    if (elem.bytes * t.length! > STACK_BOTTOM) throw new Diagnostic(at,'Array does not fit in memory');
    return array(elem,t.length!);
  }
  function copy(node: Tree): Tree {
    const clone = {...node,children:node.children.map(copy)};
    if (node.declared) {
      clone.declared = resolve(node.declared,node);
      clone.annotation = clone.declared.name;
      if (node.kind === 'Sizeof' || node.kind === 'Cast') clone.text = clone.annotation;
    }
    if (node.typeArgs) clone.typeArgs = node.typeArgs.map(t=>resolve(t,node));
    return clone;
  }
  const node = copy(template);
  node.text = name;
  delete node.typeParams;
  return node;
}

export function analyze(root: Tree) {
  const functions = new Map<string, FunctionInfo>();
  const templates = new Map<string,Tree>();
  const targets = new Map<Tree,FunctionInfo>();
  const ports = new Map<string, Port>();
  const globals = new Map<string,Tree>();
  const types = new Map<Tree,Ty>();
  const bindings = new Map<Tree,Binding>();
  const temps = new Map<Tree,number>();
  const decay = new Map<Tree,number>();
  const literals = new Map<Tree,string>();
  const panics = new Map<Tree,string>();
  const helpers = new Set<string>();
  function fail(at: Tree, message: string): never { throw new Diagnostic(at,message); }
  function expect(at: Tree, actual: Ty, required: Ty) {
    if (actual !== NEVER && !actual.same(required)) fail(at,'Expected ' + required + ', got ' + actual);
  }
  function register(node: Tree, label: string, depth = 0, template?: Tree) {
    const type = signature(node.children.slice(0,-1).map(p=>p.declared!),node.declared!);
    const fn: FunctionInfo = {node,label,template,type,depth,sites:[],variables:[],slots:0,entry:0,frame:0,exit:0,end:0};
    functions.set(node.text,fn);
    types.set(node,type);
    return fn;
  }
  let instances = 0;
  function specialize(site: Tree, template: Tree, caller: FunctionInfo) {
    const params = template.typeParams!, args = site.typeArgs;
    if (!args) fail(site,'Specify type arguments for ' + site.text + '<' + params.join(', ') + '>');
    if (args.length !== params.length)
      fail(site,site.text+' expects '+params.length+' type argument'+(params.length===1?'':'s')+', got '+args.length);
    if (args.some(t=>!t.size)) fail(site,'Type arguments must have storage');
    const name = site.text + '<' + args.join(', ') + '>';
    let fn = functions.get(name);
    if (!fn) {
      // A recursive reference to the same instance reuses its signature.
      // A fresh type on each pass (f<T> calling f<*T>) needs a finite bound.
      if (caller.depth >= 64 || instances >= 512)
        fail(site,'Generic specialization limit exceeded in ' + site.text + '. Check for expanding recursion.');
      const label = '__mono_' + instances++ + '_' + site.text;
      fn = register(instantiate(template,args,name),label,caller.depth+1,template);
    }
    fn.sites.push(site);
    targets.set(site,fn);
    return fn.type;
  }
  let address = STACK_BOTTOM;
  const names = new Set(['ALLOC','FREE','NULL']);
  for (const node of root.children) {
    const name = node.text;
    if (names.has(name.toUpperCase())) fail(node,'Duplicate or reserved global ' + name);
    names.add(name.toUpperCase());
    if (node.kind === 'Function') {
      if (node.typeParams) templates.set(name,node);
      else register(node,'fn_'+name);
    } else if (node.kind === 'Static') {
      if (!node.declared!.size) fail(node,'A static needs storage');
      globals.set(name,node);
      types.set(node,node.declared!);
    } else {
      if (!['lamp','switch','textin','textout'].includes(node.annotation!)) fail(node,'Unknown device ' + node.annotation);
      const width = node.annotation === 'textout' ? Number(node.children[0].text) : 1;
      if (width < 1 || width > address) fail(node,'Invalid device width or too little memory');
      address -= width;
      ports.set(name,{node,address,width});
      types.set(node,node.annotation === 'textout' ? array(CHAR,width) :
        pointer(node.annotation === 'textin' ? CHAR : BOOL));
    }
  }
  function entry(name: string, at: Tree) {
    if (templates.has(name)) fail(templates.get(name)!,name+' cannot be a generic entry point');
    const f = functions.get(name) ?? fail(at,'Missing function ' + name);
    if (f.node.children.length !== 1 || (f.node.declared !== UNIT && !(at === root && f.node.declared === NEVER))) fail(f.node,name + ' must have no parameters and return ()');
    return f;
  }
  const main = entry('main',root);
  for (const port of ports.values()) {
    const arg = port.node.children[0];
    if (arg?.kind === 'Name' && arg.text !== '_') port.handler = entry(arg.text,arg);
  }
  // Map iteration visits newly registered instances after their callers.
  for (const fn of functions.values()) {
    try { checkFunction(fn); }
    catch (error) {
      if (fn.template && error instanceof Diagnostic)
        throw new Diagnostic(error.at,'In ' + fn.node.text + ' · ' + error.reason);
      throw error;
    }
  }
  return { functions, templates, targets, main, ports, types, bindings, globals, temps, decay, literals, helpers, panics, limit:address & ~3 };

  function checkFunction(fn: FunctionInfo) {
    const body = fn.node.children.at(-1)!;
    const env: Map<string,Binding>[] = [new Map()];
    const loops: boolean[] = [];
    let staticInit = false;
    function reserve(t: Ty, node: Tree) {
      fn.slots += t.size;
      if (fn.slots > 1022) fail(node,'Frame exceeds the 1024-word stack');
      return -fn.slots*4;
    }
    function declare(node: Tree, type: Ty, scope: Tree) {
      const current = env.at(-1)!;
      if (current.has(node.text)) fail(node,'Duplicate binding ' + node.text);
      if (!type.size) fail(node,'A variable must hold a value');
      const binding = {node,type,scope,offset:reserve(type,node),from:0,until:0};
      current.set(node.text,binding);
      bindings.set(node,binding);
      fn.variables.push(binding);
      types.set(node,type);
    }
    function find(node: Tree) {
      for (let i = env.length-1; i>=0; i--) {
        const value = env[i].get(node.text);
        if (value) return value;
      }
    }
    function lvalue(n: Tree) {
      return n.kind === 'Index' || (n.kind === 'Unary' && n.text === '*') ||
        (n.kind === 'Name' && (find(n) || globals.has(n.text) || ports.get(n.text)?.node.annotation === 'textout'));
    }
    type Access = 'read' | 'write' | 'address';
    function checkDevice(base: Tree, node: Tree, access: Access) {
      if (access === 'address') return;
      while (base.kind === 'Binary' || base.kind === 'Cast') base = base.children[0];
      if (base.kind !== 'Name' || bindings.has(base)) return;
      const device = ports.get(base.text);
      if (!device) return;
      const input = ['switch','textin'].includes(device.node.annotation!);
      if (input === (access === 'write')) fail(node,base.text + ' is ' + (input ? 'read only' : 'write only'));
    }
    function check(node: Tree, scope: Tree, hint?: Ty, access: Access = 'read'): Ty {
      const [x,y,z] = node.children, op = node.text;
      const expr = (v: Tree, want?: Ty) => check(v,scope,want);
      const requireType = (v: Tree,t: Ty) => expect(v,expr(v,t),t);
      let result = UNIT;
      if (staticInit && !['Array','Repeat','Sizeof','Number','Char','Bool','String','Name','Unary','Cast'].includes(node.kind))
        fail(node,'A static initializer must be constant');
      switch (node.kind) {
        case 'Asm': {
          const seen = new Set<string>();
          for (const input of node.children.slice(0,-1)) {
            if (seen.has(input.text)) fail(input,'Duplicate asm input register ' + input.text);
            seen.add(input.text);
            const t = expr(input.children[0]);
            if (t.size !== 1 || t.array) fail(input,'An asm input must fit in one register. Got ' + t);
            types.set(input,t);
          }
          result = op ? UINT : UNIT;
          break;
        }
        case 'Block': {
          env.push(new Map());
          for (const child of node.children) {
            const t = check(child,node,child === node.children.at(-1) ? hint : undefined);
            if (result !== NEVER) result = t;
          }
          env.pop();
          break;
        }
        case 'Sizeof': result = UINT; break;
        case 'Number':
          result = hint?.numeric ? hint : UINT;
          if (Number(op) > (result === BYTE ? 255 : result === INT ? 0x7fffffff : 0xffffffff)) fail(node,'Integer out of range for ' + result);
          break;
        case 'Bool': result = BOOL; break;
        case 'Char': result = CHAR; break;
        case 'String':
          if (hint?.array) {
            result = array(CHAR,node.value!.length);
            if (!node.value!.length) fail(node,'An empty string requires a slice');
          } else result = slice(CHAR);
          if (!staticInit || result.slice) literals.set(node,'__str_'+literals.size);
          break;
        case 'Name': {
          const binding = find(node);
          const template = templates.get(op);
          if (template && !binding) result = specialize(node,template,fn);
          else if (node.typeArgs) fail(node,op + ' is not a generic function');
          else if (binding) { bindings.set(node,binding); result = binding.type; }
          else if (ports.has(op)) {
            result = types.get(ports.get(op)!.node)!;
            if (result.array) checkDevice(node,node,access);
          }
          else if (globals.has(op)) {
            if (staticInit) fail(node,'A static cannot read another variable');
            result = globals.get(op)!.declared!;
          } else if (op === 'null') result = hint?.pointer ? hint : pointer(UINT);
          else if (functions.has(op)) result = functions.get(op)!.type;
          else if (builtins.has(op)) { helpers.add(op); result = builtins.get(op)!; }
          else fail(node,'Unknown variable ' + op);
          break;
        }
        case 'Let': {
          const t = expr(x,node.declared);
          if (node.declared) expect(x,t,node.declared);
          declare(node,t,scope);
          if (t.array && (x.kind === 'Array' || x.kind === 'Repeat')) temps.set(x,bindings.get(node)!.offset);
          return UNIT;
        }
        case 'Discard': if (expr(x) === NEVER) result = NEVER; break;
        case 'Return':
          if (fn.node.declared === NEVER) fail(node,'A diverging function cannot return');
          expect(node,x ? expr(x,fn.node.declared) : UNIT,fn.node.declared!);
          result = NEVER;
          break;
        case 'Call': {
          // A user-defined function or binding named panic takes precedence.
          if (x.kind === 'Name' && x.text === 'panic' && !x.typeArgs && !templates.has('panic') && !find(x) && !functions.has('panic') && !globals.has('panic') && !ports.has('panic')) {
            if (node.children.length > 2 || (y && y.kind !== 'String'))
              fail(node,'Use panic() or panic("message") with a string literal');
            panics.set(node,y?.value ?? '');
            if (y) types.set(y,slice(CHAR));
            types.set(x,signature(y ? [slice(CHAR)] : [],NEVER));
            result = NEVER;
            break;
          }
          if (x.kind === 'Name' && !find(x) && !globals.has(x.text) && !functions.has(x.text) && !templates.has(x.text) && !builtins.has(x.text))
            fail(x,'Unknown function ' + x.text);
          const callee = expr(x);
          if (!callee.callable) fail(x,'Expected a function');
          const args = callee.args!;
          if (args.length !== node.children.length-1) fail(node,(x.text || 'Function') + ' expects ' + args.length + ' arguments');
          args.forEach((t,i)=>{
            const arg = node.children[i+1], actual = expr(arg,t);
            if (x.text === 'free' && !bindings.has(x) && (actual.pointer || actual.slice)) return;
            expect(arg,actual,t);
          });
          result = callee.result!;
          if (result.array) temps.set(node,reserve(result,node));
          break;
        }
        case 'If': {
          requireType(x,BOOL);
          const a = expr(y,hint), b = z ? expr(z,hint ?? (a === NEVER ? undefined : a)) : UNIT;
          result = a === NEVER ? b : a;
          expect(z ?? y,b,result);
          break;
        }
        case 'Loop': case 'While':
          if (y) requireType(x,BOOL);
          loops.push(false);
          expr(y ?? x);
          if (!loops.pop() && !y) result = NEVER;
          break;
        case 'Break': case 'Continue':
          if (!loops.length) fail(node,node.kind + ' outside a loop');
          if (node.kind === 'Break') loops[loops.length-1] = true;
          result = NEVER;
          break;
        case 'Assign': {
          if (x.kind === 'Field') {
            expr(x);
            fail(x,'Field '+x.text+' is read only');
          }
          if (!lvalue(x)) fail(x,'Expected a variable, index or dereference');
          const target = check(x,scope,undefined,'write');
          requireType(y,target);
          break;
        }
        case 'Cast': {
          result = node.declared!;
          const t = check(x,scope,undefined,result.pointer ? 'address' : 'read');
          if (!canCast(t,result)) {
            let advice = '';
            if (t.same(result)) advice = ' Remove the redundant cast.';
            else if (t.pointer && t.element!.array && result.slice && t.element!.element!.same(result.element!))
              advice = ' An array pointer converts implicitly where this slice is expected. Remove the cast.';
            else if (t.pointer && result.slice) advice = ' A raw pointer has no slice length.';
            else if ((t.array || t.slice) && result.pointer)
              advice = ' Use .ptr for a pointer to the first element (*' + t.element + ').';
            else if (t.slice && result.slice) advice = ' Convert the elements individually.';
            else if (t.array && result.slice && t.element!.same(result.element!)) advice = ' Use a range such as array[..] to create a slice.';
            else if (result.pointer && (t.numeric || t === CHAR || t === BOOL))
              advice = ' Only uint can be used as a numeric address.';
            else if (t.pointer && (result.numeric || result === CHAR || result === BOOL))
              advice = ' A raw address can only be converted directly to uint.';
            fail(node,'Cannot cast ' + t + ' to ' + result + '.' + advice);
          }
          if (staticInit && t.array && x.kind !== 'Name') fail(node,'Give the array storage before taking its address');
          break;
        }
        case 'Unary': {
          if (staticInit && op !== '-') fail(node,'Expected a constant');
          if (op === '-' && x.kind === 'Number' && Number(x.text) === 2147483648) {
            types.set(x,UINT); result = INT; break;
          }
          if (op === '*' && x.kind === 'Name' && !find(x) && ports.get(x.text)?.node.annotation === 'textout')
            fail(node,x.text+' is a write only array. Use '+x.text+'[0] to write its first character');
          const t = op === '&' ? check(x,scope,undefined,'address') : expr(x,op === '-' ? INT : undefined);
          if (op === '*') {
            if (!t.pointer) fail(x,'Expected a pointer');
            checkDevice(x,node,access);
            result = t.element!;
          } else if (op === '&') {
            if (x.kind === 'Range') fail(node,'A range already produces a slice. Remove the leading &');
            if (!lvalue(x) && x.kind !== 'Array' && x.kind !== 'Repeat') fail(node,'Expected an addressable value');
            result = pointer(t);
          } else if (op === '!') { expect(x,t,BOOL); result = BOOL; }
          else { expect(x,t,INT); result = INT; }
          break;
        }
        case 'Array': case 'Repeat': {
          const elem = expr(x,hint?.element);
          const count = node.kind === 'Repeat' ? Number(op) : node.children.length;
          if (!elem.size || count * elem.bytes > STACK_BOTTOM) fail(node,'Invalid array size');
          for (const item of node.children.slice(1)) requireType(item,elem);
          result = array(elem,count);
          break;
        }
        case 'Field': {
          const t = check(x,scope,undefined,'address');
          if ((t.slice || t.array) && (op === 'size' || op === 'ptr')) {
            result = op === 'size' ? UINT : pointer(t.element!);
            break;
          }
          const subject = x.kind === 'Name' ? 'Value `'+x.text+'`' : 'Value';
          const fields = t.slice || t.array ? ' Available fields: `size`, `ptr`.' : '';
          throw new Diagnostic(node.field!,subject+' of type `'+t+'` has no field named `'+op+'`.'+fields);
        }
        case 'Index': case 'Range': {
          const t = check(x,scope,undefined,'address');
          if (node.kind === 'Index') checkDevice(x,node,access);
          if (t.pointer && node.kind === 'Range') fail(x,'Cannot slice a raw pointer without a size');
          if (!t.array && !t.slice && !t.pointer) fail(x,'Expected an array, slice or pointer');
          requireType(y,UINT);
          if (z) requireType(z,UINT);
          const lo = y?.kind === 'Number' ? Number(y.text) : undefined;
          const hi = z?.kind === 'Number' ? Number(z.text) : undefined;
          if (lo !== undefined && ((t.array && (lo > t.length! || (lo === t.length && node.kind === 'Index'))) ||
              (hi !== undefined && lo > hi))) fail(y,'Index or range out of bounds');
          if (hi !== undefined && t.array && hi > t.length!) fail(z,'Range out of bounds');
          result = node.kind === 'Index' ? t.element! : slice(t.element!);
          break;
        }
        case 'Binary': {
          const logic = op === '&&' || op === '||';
          const shift = op === '<<' || op === '>>';
          const rightFirst = (x.kind === 'Number' && y.kind !== 'Number' && !shift) || (x.kind === 'Name' && x.text === 'null');
          const right = rightFirst ? expr(y,hint?.numeric ? hint : undefined) : undefined;
          const a = expr(x,right ?? (hint?.numeric ? hint : undefined));
          const b = right ?? expr(y,shift || (a.pointer && (op === '+' || op === '-')) ? UINT : a);
          if (logic) { expect(x,a,BOOL); expect(y,b,BOOL); result = BOOL; }
          else if (['==','!=','<','>','<=','>='].includes(op)) {
            if (a.size !== 1 || a.array || ((a.callable || a === BOOL) && !['==','!='].includes(op))) fail(x,'Cannot compare ' + a);
            expect(y,b,a);
            result = BOOL;
          } else if ((op === '+' || op === '-') && a.pointer) {
            expect(y,b,UINT);
            result = a;
          } else {
            if (!a.numeric) fail(x,'Expected an integer');
            expect(y,b,shift ? UINT : a);
            result = a;
          }
          break;
        }
      }
      if (result.pointer && result.element!.array && hint?.slice && hint.element!.same(result.element!.element!)) {
        decay.set(node,result.element!.length!);
        result = hint;
      }
      types.set(node,result);
      return result;
    }
    if (fn === main) {
      staticInit = true;
      for (const g of globals.values()) expect(g,check(g.children[0],root,g.declared),g.declared!);
      staticInit = false;
    }
    const params = fn.node.children.slice(0,-1);
    if (body.kind === 'AsmBody') {
      // Raw functions receive ABI arguments directly. They have no Ember frame.
      const names = new Set<string>();
      for (const p of params) {
        if (!p.declared!.size) fail(p,'A parameter must hold a value');
        if (names.has(p.text)) fail(p,'Duplicate parameter ' + p.text);
        names.add(p.text);
        types.set(p,p.declared!);
      }
      return;
    }
    for (const p of params) declare(p,p.declared!,body);
    expect(body,check(body,body,fn.node.declared),fn.node.declared!);
    function allocate(n: Tree) {
      if ((n.kind === 'Array' || n.kind === 'Repeat') && !temps.has(n)) temps.set(n,reserve(types.get(n)!,n));
      n.children.forEach(allocate);
    }
    allocate(body);
  }
}
export type Analysis = ReturnType<typeof analyze>;
