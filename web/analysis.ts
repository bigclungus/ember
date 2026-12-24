import type { Tree } from './language.js';
import type { Ty } from './types.js';

export interface Binding {
  node: Tree;
  type: Ty;
  scope: Tree;
  previous?: Binding;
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
export interface Analysis {
  main: FunctionInfo;
  functions: Map<string,FunctionInfo>;
  templates: Map<string,Tree>;
  records: Map<string,Tree>;
  globals: Map<string,Tree>;
  globalLabels: Map<string,string>;
  types: Map<Tree,Ty>;
  bindings: Map<Tree,Binding>;
  ports: Map<string,Port>;
  helpers: Set<string>;
}

type IDs = Record<string, number>;
export interface WireAnalysis {
  variables: Record<string, Omit<Binding,'type'|'scope'|'node'|'previous'> & {node:number;scope:number;ty:string;previous:number|null}>;
  functions: Record<string, Omit<FunctionInfo,'type'|'node'|'template'|'variables'|'sites'> &
    {node:number;template:number|null;ty:string;variables:number[];sites:number[]}>;
  ports: Record<string, {node:number;address:number;width:number;handler:string|null}>;
  types: Record<string,string>;
  bindings: IDs;
  records: IDs;
  templates: IDs;
  globals: IDs;
  global_labels: Record<string,string>;
  helpers: string[];
}

export function analysis(a: WireAnalysis, nodes: Tree[], types: Map<string,Ty>): Analysis {
  const trees = (ids: IDs) => new Map(Object.entries(ids).map(([name,id])=>[name,nodes[id]]));
  const variables = new Map<number,Binding>();
  for (const [id,v] of Object.entries(a.variables)) {
    variables.set(+id,{...v,node:nodes[v.node],scope:nodes[v.scope],type:types.get(v.ty)!,previous:undefined});
  }
  for (const [id,v] of Object.entries(a.variables))
    if (v.previous != null) variables.get(+id)!.previous = variables.get(v.previous);
  const functions = new Map<string,FunctionInfo>();
  for (const [name,f] of Object.entries(a.functions)) {
    functions.set(name,{...f,node:nodes[f.node],template:f.template ? nodes[f.template] : undefined,
      type:types.get(f.ty)!,sites:f.sites.map(i=>nodes[i]),variables:f.variables.map(i=>variables.get(i)!)});
  }
  return {functions,main:functions.get('<value>') ?? functions.get('main')!,helpers:new Set(a.helpers),
    records:trees(a.records),templates:trees(a.templates),globals:trees(a.globals),globalLabels:new Map(Object.entries(a.global_labels)),
    bindings:new Map(Object.entries(a.bindings).map(([id,v])=>[nodes[+id],variables.get(v)!])),
    types:new Map(Object.entries(a.types).map(([id,t])=>[nodes[+id],types.get(t)!])),
    ports:new Map(Object.entries(a.ports).map(([name,p])=>[name,{...p,node:nodes[p.node],
      handler:p.handler ? functions.get(p.handler) : undefined}]))};
}
