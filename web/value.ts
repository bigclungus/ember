import { compile, stopReason, type Build } from './compiler.js';
import { cpuExports, MEMORY_BYTES, type Cpu } from './cpu.js';
import { cpuModule, disconnected } from './toolchain.js';
import { displayWord, type Ty } from './types.js';

const faults: Record<number,string> = {
  2:'Invalid instruction', 3:'Memory access fault', 6:'Stack overflow', 7:'Stack underflow',
  8:'Invalid stack pointer', 9:'Invalid return address', 10:'Division by zero',
  11:'IRET outside an interrupt handler', 12:'Halted before producing a value', 13:'Alignment fault',
  14:'Invalid software interrupt vector', 15:'Nested software interrupt'
};

export function evaluate(main:string, files:Map<string,string>, expression:string, entry?:string) {
  const build = compile(main,files,expression,entry);
  if (build.error) throw build.error;
  const result = build.analysis!.main.variables.find(v=>v.node.text==='<value>')!;
  const cpu = cpuExports(new WebAssembly.Instance(cpuModule,disconnected));
  cpu.configure(build.program!.memoryBytes,build.program!.stackBytes);
  cpu.enable_stack();
  for (const w of build.program!.words) if (!cpu.append(w)) throw Error('Cannot load expression');
  for (const d of build.program!.devices) {
    for (let i=0;i<(d.width || 1);i++) {
      if (!cpu.device_add(d.address+i,{lamp:1,switch:2,textout:3,textin:4}[d.kind])) throw Error('Cannot map IO');
    }
    if (d.handler!==undefined) cpu.device_handler(d.address,d.handler);
  }
  for (let steps=0;steps<100000;steps++) {
    // Pause immediately after storing the result, while its frame is live.
    if (cpu.pc()===result.from) return {cpu,build,type:result.type,address:cpu.register_f()+result.offset,steps};
    const status = cpu.step();
    if (status!==1) throw Error(stopReason(build,cpu) ?? faults[status] ?? 'Execution stopped');
  }
  throw Error('Expression exceeded 100,000 instructions');
}

type State = {cpu:Cpu;build:Build};
function el<K extends keyof HTMLElementTagNameMap>(kind:K, text='', cls='') {
  const node = document.createElement(kind);
  node.className = cls;
  node.textContent = text;
  return node;
}

function hex(cpu:Cpu, at:number, bytes:number) {
  const raw = Array.from({length:Math.min(16,bytes)},(_,i)=>cpu.memory_byte(at+i).toString(16).padStart(2,'0'));
  return raw.join(' ')+(bytes>16?' …':'');
}

// A reference to the same address can have several types (e.g. a struct
// and its first field). Only cut cycles on the current typed ancestry.
export function describe(state:State, type:Ty, at:number) {
  const {cpu,build} = state;
  const valid = (at:number,bytes:number) => at>=0 && at+bytes <= (build.program?.memoryBytes ?? MEMORY_BYTES);
  if (!valid(at,type.bytes)) return {error:'Outside memory'};
  if (type.bytes && !type.narrow && !type.array && at%4) return {error:'Unaligned address'};
  const word = type.narrow ? cpu.memory_byte(at) : type.bytes>=4 && at%4===0 ? cpu.memory_read(at)>>>0 : 0;
  if (type.record) {
    const tag = type.kind==='enum' ? word : 0;
    const shape = type.shapes[tag];
    if (!shape) return {error:'Invalid tag '+tag};
    return {shape, text:type.kind==='enum' ? shape.name+' · tag '+tag : shape.fields.length ? '' : 'unit'};
  }
  if (type.array || type.slice) {
    const base = type.array ? at : word;
    const size = type.array ? type.length : cpu.memory_read(at+4)>>>0;
    let text = (type.slice ? 'ptr @'+base+' · ' : '')+'size '+size;
    if (size && !valid(base,size*type.stride)) return {error:text+' · outside memory'};
    if (type.element!.kind==='char') {
      const chars = Array.from({length:Math.min(size,64)},(_,i)=>cpu.memory_byte(base+i));
      text = JSON.stringify(String.fromCharCode(...chars))+(size>64?'…':'')+' · '+text;
    }
    return {base,size,text};
  }
  if (type.kind==='pointer') {
    if (type.element?.kind==='()') return {text:'opaque @'+word};
    return {target:word,text:'→ @'+word};
  }
  if (type.callable) {
    const f = [...build.analysis!.functions.values()].find(f=>f.entry===word);
    return {text:(f?.node.text ?? 'unknown function')+' @'+word};
  }
  return {text:displayWord(type,word)};
}

function render(state:State, name:string, type:Ty, at:number, offset:number | null, path:string[]) {
  const info = describe(state,type,at);
  const key = type.name+'@'+at;
  const error = info.error ?? (path.includes(key) ? 'Cycle to @'+at : path.length>=48 ? 'Depth limit' : '');
  const canOpen = !error && (info.shape?.fields.length || info.target!==undefined || info.size || type.slice);
  const box = el('div','','value-node');
  const heading = el(canOpen ? 'summary' : 'div','','value-heading');
  const pos = (offset===null?'':'+'+offset+' · ')+'@'+at+' · '+type.bytes+' B';
  heading.append(el('strong',name),el('code',type.name,'value-type'),
    el('span',error || info.text,error?'value-error':'value-data'),el('small',pos));
  if (!info.error && type.bytes) heading.append(el('code',hex(state.cpu,at,type.bytes),'value-hex'));
  if (!canOpen) { box.append(heading); return box; }
  const details = el('details');
  details.append(heading);
  box.append(details);
  const expand = () => {
    const parents = [...path,key];
    if (info.shape) {
      if (type.kind==='enum') details.append(el('div','+0 · tag = '+state.cpu.memory_read(at),'value-meta'));
      for (const field of info.shape.fields) {
        details.append(render(state,field.name,field.type,at+field.offset,field.offset,parents));
      }
    } else if (info.target!==undefined) {
      details.append(render(state,'*'+name,type.element!,info.target,null,parents));
    } else if (info.size!==undefined) {
      const {size,base} = info;
      if (type.slice) details.append(el('div','+0 · ptr @'+base+'    +4 · size '+size,'value-meta'));
      let i = 0;
      const more = el('button','Show more','file-link');
      function page() {
        more.remove();
        const end = Math.min(i+16,size);
        for (;i<end;i++) {
          const delta = i*type.stride;
          details.append(render(state,'['+i+']',type.element!,base+delta,delta,parents));
        }
        if (i<size) details.append(more);
      }
      more.onclick = page;
      page();
    }
  };
  if (!path.length) { details.open=true; expand(); }
  else details.addEventListener('toggle',expand,{once:true});
  return box;
}

export function valueView(project:()=>{entry?:string;main:string;files:Map<string,string>;loading:boolean}) {
  const input = document.getElementById('value-expr') as HTMLInputElement;
  const form = document.getElementById('value-form') as HTMLFormElement;
  const status = document.getElementById('value-status')!;
  const tree = document.getElementById('value-tree')!;
  function clear() { tree.replaceChildren(); status.textContent=''; }
  input.oninput = clear;
  form.onsubmit = event=>{
    event.preventDefault();
    clear();
    status.classList.remove('error');
    try {
      const {main,files,loading,entry} = project();
      if (loading) throw Error('Resolve library imports before inspecting a value.');
      const state = evaluate(main,files,input.value,entry);
      tree.append(render(state,'result',state.type,state.address,null,[]));
      status.textContent = state.type.name+' · '+state.type.bytes+' bytes · '+state.steps+' instructions';
    } catch (error) {
      status.classList.add('error');
      status.textContent = error instanceof Error ? error.message : String(error);
    }
  };
  return {clear};
}
