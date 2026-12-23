import { Diagnostic, type Tree } from './language.js';

export interface Binding {
  node: Tree;
  type: string;
  scope: Tree;
  offset: number;
  // Instruction intervals are half-open. Locals only become live after initialization.
  from: number;
  until: number;
}
export interface FunctionInfo {
  node: Tree;
  label: string;
  variables: Binding[];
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
export function analyze(root: Tree) {
  const functions = new Map<string, FunctionInfo>();
  const ports = new Map<string, Port>();
  const types = new Map<Tree, string>();
  const bindings = new Map<Tree, Binding>();
  function fail(at: Tree, message: string): never { throw new Diagnostic(at, message); }
  function expect(at: Tree, actual: string, required: string) {
    if (actual !== '!' && actual !== required) fail(at, 'Expected ' + required + ', got ' + actual);
  }
  let address = 31744;
  const names = new Set<string>();
  for (const node of root.children) {
    const name = node.text;
    if (names.has(name.toUpperCase())) fail(node, 'Duplicate global ' + name + ' (assembly labels ignore case)');
    names.add(name.toUpperCase());
    if (node.kind === 'Function') {
      functions.set(name, {node, label:'fn_' + name, variables:[], entry:0, frame:0, exit:0, end:0});
    } else {
      if (!['lamp','switch','textin','textout'].includes(node.annotation!)) fail(node, 'Unknown device ' + node.annotation);
      const width = node.annotation === 'textout' ? Number(node.children[0].text) : 1;
      if (width < 1 || width > address) fail(node, 'Invalid device width or too little memory');
      address -= width;
      ports.set(name, {node, address, width});
      types.set(node, '*uint');
    }
  }
  function entry(name: string, at: Tree) {
    const f = functions.get(name) ?? fail(at, 'Missing function ' + name);
    if (f.node.children.length !== 1 || f.node.annotation !== '()') fail(f.node, name + ' must have no parameters and return ()');
    return f;
  }
  const main = entry('main', root);
  for (const port of ports.values()) {
    const arg = port.node.children[0];
    if (arg?.kind === 'Name' && arg.text !== '_') port.handler = entry(arg.text, arg);
  }
  for (const fn of functions.values()) checkFunction(fn);
  return { functions, main, ports, types, bindings };

  function checkFunction(fn: FunctionInfo) {
    const body = fn.node.children.at(-1)!;
    const env: Map<string, Binding>[] = [new Map()];
    let slots = 0, loops = 0;
    function declare(node: Tree, type: string, scope: Tree, stackOffset?: number) {
      const current = env.at(-1)!;
      if (current.has(node.text)) fail(node, 'Duplicate binding ' + node.text);
      if (type === '()' || type === '!') fail(node, 'A variable must hold a word');
      const offset = stackOffset ?? --slots;
      const binding = {node, type, scope, offset, from:0, until:0};
      current.set(node.text, binding);
      bindings.set(node, binding);
      fn.variables.push(binding);
      types.set(node, type);
    }
    fn.node.children.slice(0,-1).forEach((p, i) => declare(p, p.annotation!, body, i >= 3 ? i - 1 : undefined));
    function find(node: Tree) {
      for (let i = env.length - 1; i >= 0; i--) {
        const value = env[i].get(node.text);
        if (value) return value;
      }
    }
    function check(node: Tree, scope: Tree, write = false): string {
      const [x,y,z] = node.children;
      const expr = (v: Tree) => check(v, scope);
      const uint = (v: Tree) => expect(v, expr(v), 'uint');
      const op = node.text;
      let result = '()';
      switch (node.kind) {
        case 'Block': {
          env.push(new Map());
          for (const child of node.children) {
            const t = check(child, node);
            if (result !== '!') result = t;
          }
          env.pop();
          break;
        }
        case 'Number':
          if (Number(op) > 0xffffffff) fail(node, 'Integer exceeds 32 bits');
          result = 'uint';
          break;
        case 'Name': {
          const binding = find(node);
          if (binding) { bindings.set(node, binding); result = binding.type; }
          else if (ports.has(op)) result = '*uint';
          else fail(node, 'Unknown variable ' + op);
          break;
        }
        case 'Let': {
          const actual = expr(x);
          if (node.annotation) expect(x, actual, node.annotation);
          declare(node, actual, scope);
          return '()';
        }
        case 'Discard':
          if (expr(x) === '!') result = '!';
          break;
        case 'Return':
          expect(node, x ? expr(x) : '()', fn.node.annotation!);
          result = '!';
          break;
        case 'Call': {
          const callee = functions.get(op) ?? fail(node, 'Unknown function ' + op);
          const args = callee.node.children.slice(0,-1);
          if (args.length !== node.children.length) fail(node, op + ' expects ' + args.length + ' arguments');
          node.children.forEach((arg,i) => expect(arg, expr(arg), args[i].annotation!));
          result = callee.node.annotation!;
          break;
        }
        case 'If': {
          uint(x);
          const a = expr(y), b = z ? expr(z) : '()';
          result = a === '!' ? b : a;
          expect(z ?? y, b, result);
          break;
        }
        case 'Loop': case 'While':
          if (y) uint(x);
          loops++;
          expr(y ?? x);
          loops--;
          break;
        case 'Break': case 'Continue':
          if (!loops) fail(node, node.kind + ' outside a loop');
          result = '!';
          break;
        case 'Assign':
          if (!(x.kind === 'Name' && find(x)) && !(x.kind === 'Unary' && x.text === '*')) fail(x, 'Expected a local variable or a dereference');
          expect(y, expr(y), check(x, scope, true));
          break;
        case 'Cast':
          if (expr(x) === '()' || op === '()') fail(node, 'Cannot cast unit');
          result = op;
          break;
        case 'Unary': {
          const t = expr(x);
          if (op === '*') {
            if (!t.startsWith('*')) fail(x, 'Expected a pointer');
            let base = x;
            while (base.kind === 'Binary' || base.kind === 'Cast') base = base.children[0];
            const device = base.kind === 'Name' && !bindings.has(base) && ports.get(base.text);
            if (device && write === ['switch','textin'].includes(device.node.annotation!)) {
              fail(node, base.text + ' is ' + (write ? 'read only' : 'write only'));
            }
            result = t.slice(1);
          } else if (op === '&') {
            if (x.kind !== 'Name' || !bindings.has(x)) fail(node, 'Expected a local variable');
            result = '*' + t;
          } else { expect(x, t, 'uint'); result = 'uint'; }
          break;
        }
        case 'Binary': {
          const a = expr(x), b = expr(y);
          result = 'uint';
          if (['==','!=','<','>','<=','>='].includes(op)) {
            if (a === '()') fail(x, 'Cannot compare unit');
            expect(y, b, a);
          } else if ((op === '+' || op === '-') && a.startsWith('*')) {
            expect(y, b, 'uint');
            result = a;
          } else {
            expect(x, a, 'uint');
            expect(y, b, 'uint');
          }
          break;
        }
      }
      types.set(node, result);
      return result;
    }
    expect(body, check(body, body), fn.node.annotation!);
    types.set(fn.node, fn.node.annotation!);
  }
}
export type Analysis = ReturnType<typeof analyze>;
