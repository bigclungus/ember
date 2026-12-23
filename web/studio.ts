import { displayWord, type Ty } from './types.js';
import { upgradeDeclarations } from './language.js';
import { readSetting, writeSetting } from './program-storage.js';
import { highlightEditor } from './syntax.js';
import { compile, sourcePC, location, type Build } from './compiler.js';
import type { Span, Tree } from './language.js';
import { MEMORY_BYTES, STACK_BOTTOM, type Cpu } from './cpu.js';
import type { LineAddresses } from './assembler.js';

const get = (id: string) => document.getElementById(id)!;
const button = (id: string) => get(id) as HTMLButtonElement;
function create<K extends keyof HTMLElementTagNameMap>(tag: K, content = '', cls = '') {
  const item = document.createElement(tag);
  item.textContent = content;
  item.className = cls;
  return item;
}
function read(key: string) {
  try { return readSetting(localStorage, key); } catch { return null; }
}
function save(key: string, value: string) {
  try { writeSetting(localStorage, key, value); return true; } catch { return false; }
}

export function studio(cpu: Cpu, load: (text: string, build?: Build, run?: boolean) => void, refresh: () => void) {
  const source = get('source') as HTMLTextAreaElement, asm = get('program') as HTMLTextAreaElement;
  const stage = get('stage'), notice = get('compiler-status'), side = get('side-pane');
  const stages = [...document.querySelectorAll<HTMLButtonElement>('.stage-tabs button')];
  const workspace = document.querySelector<HTMLElement>('.layout')!;
  const split = get('split'), listing = get('listing'), locals = get('panel-locals');
  let current: Build, transferred: Build | undefined, activeStage = 'AST';
  let marks: [HTMLElement,Span][] = [];
  let timer: ReturnType<typeof setTimeout>, saved = true;
  let snapshot: Build | undefined, assembly = '', pcLines: number[] = [], showSource = false;
  let activeRow: HTMLElement | undefined;
  const breaks = new Set<number>();
  source.value = upgradeDeclarations(read('source') ?? source.value);
  const numbers = get('numbers');
  const overlay = create('div','','source-mark');
  overlay.setAttribute('aria-hidden','true');
  const selection = create('div');
  overlay.append(selection);
  source.before(overlay);
  highlightEditor(source,'source');
  highlightEditor(asm,'assembly');
  function scroll() {
    numbers.style.transform = 'translateY(-' + source.scrollTop + 'px)';
    selection.style.transform = 'translate(' + -source.scrollLeft + 'px,' + -source.scrollTop + 'px)';
  }
  source.onscroll = scroll;
  function highlight(span?: Span) {
    selection.replaceChildren();
    if (!span) return;
    selection.append(source.value.slice(0,span.start), create('mark',source.value.slice(span.start,span.end)), source.value.slice(span.end) + '\n');
    scroll();
  }
  function select(span: Span) {
    mobile(false);
    source.focus({preventScroll:true});
    source.setSelectionRange(span.start,span.end);
    source.scrollTop = Math.max(0, (span.line-3)*24);
    source.scrollLeft = Math.max(0, (span.col-8)*9);
    highlight();
  }
  function row(parent: HTMLElement, span: Span, tag: string, value: string) {
    const el = create('button','','artifact');
    el.append(create('span',tag),create('code',value));
    el.onmouseenter = () => highlight(span);
    el.onmouseleave = () => highlight();
    el.onclick = () => select(span);
    marks.push([el,span]);
    parent.append(el);
  }
  function tree(parent: HTMLElement, n: Tree) {
    const text = n.text + (n.annotation ? ' : ' + n.annotation : '');
    if (!n.children.length) return row(parent,n,n.kind,text);
    const branch = create('details');
    branch.open = true;
    const title = create('summary',n.kind + ' ' + text);
    title.onmouseenter = () => highlight(n);
    title.onmouseleave = () => highlight();
    marks.push([title,n]);
    branch.append(title);
    for (const child of n.children) tree(branch,child);
    parent.append(branch);
  }
  function showStage() {
    const b = current;
    marks = [];
    highlight();
    stage.replaceChildren();
    for (const tab of stages) tab.setAttribute('aria-pressed',String(activeStage === tab.textContent));
    if (activeStage === 'Tokens') {
      for (const token of b.tokens) if (token.kind !== 'end') row(stage,token,token.line + ':' + token.col,token.kind.padEnd(12) + token.text);
    } else if (activeStage === 'AST' && b.ast) tree(stage,b.ast);
    else if (activeStage === 'Types' && b.analysis) {
      for (const [name,port] of b.analysis.ports) {
        row(stage,port.node,'IO',name + ': ' + b.analysis.types.get(port.node) + ' · ' + port.address + (port.width > 1 ? ' .. ' + (port.address+port.width-1) : ''));
      }
      for (const [name,g] of b.analysis.globals) {
        row(stage,g,'static',name + ': ' + g.declared + ' · ' + b.program?.symbols.get('__VAR_' + name.toUpperCase()));
      }
      for (const [name,fn] of b.analysis.functions) {
        row(stage,fn.node,fn.node.children.at(-1)?.kind === 'AsmBody' ? 'asm fn' : 'fn',name + ': ' + fn.type + ' · PC ' + fn.entry + ' .. ' + (fn.end-4));
        for (const v of fn.variables) row(stage,v.node,location(v),v.node.text + ': ' + v.type + ' · scope line ' + v.scope.line + ' · PC [' + v.from + ', ' + v.until + ')');
      }
      stage.append(create('h3','Expressions'));
      for (const [expr,t] of b.analysis.types) {
        if (['Block','Function','Let','Parameter','IO','Discard'].includes(expr.kind)) continue;
        row(stage,expr,t.name,b.source.slice(expr.start,expr.end).split('\n')[0]);
      }
    } else if (activeStage === 'EmberASM' && b.assembly) {
      b.assembly.split('\n').forEach((line,i) => row(stage,b.lines[i],String(b.addresses[i]?.start ?? ''),line));
    } else if (activeStage === 'Machine' && b.program) {
      b.program.words.forEach((word,i) => row(stage,b.locations[i*4],String(i*4),'0x' + (word>>>0).toString(16).padStart(8,'0') + '   ' + (word>>>0)));
    }
    if (!stage.children.length) stage.append(create('p',b.error?.message ?? 'No output yet.'));
  }
  for (const tab of stages) tab.onclick = () => {
    activeStage = tab.textContent!;
    showStage();
    side.scrollTop = 0;
  };
  function syncSelection() {
    const line = source.value.slice(0,source.selectionStart).split('\n').length;
    let first: HTMLElement | undefined;
    for (const [el,span] of marks) {
      const match = span.line === line;
      el.classList.toggle('related',match);
      if (match) first ??= el;
    }
    if (first && !side.hidden) {
      const rect = first.getBoundingClientRect(), bounds = side.getBoundingClientRect();
      if (rect.top < bounds.top + 55 || rect.bottom > bounds.bottom) side.scrollTop += rect.top - bounds.top - 65;
    }
  }
  source.onclick = source.onkeyup = syncSelection;
  source.onselect = syncSelection;
  function update() {
    clearTimeout(timer);
    current = compile(source.value,cpu.encode);
    const {error, program} = current;
    notice.replaceChildren();
    notice.classList.toggle('error',!!error);
    if (error) {
      const link = create('button',error.message);
      link.onclick = () => select(error.at);
      notice.append(link);
    } else {
      const count = current.analysis!.functions.size;
      notice.textContent = 'Compiled · ' + program!.words.length + ' words · ' + count + (count === 1 ? ' function' : ' functions');
    }
    if (!saved) notice.append(' · Draft could not be saved');
    for (const name of ['source-run','source-debug','transfer']) button(name).disabled = !!error;
    showStage();
    scroll();
  }
  function renumber() {
    numbers.textContent = source.value.split('\n').map((_,i) => i+1).join('\n');
    scroll();
  }
  source.oninput = () => {
    saved = save('source',source.value);
    renumber();
    highlight();
    marks = [];
    stage.replaceChildren();
    notice.textContent = 'Compiling…';
    clearTimeout(timer);
    timer = setTimeout(update,160);
  };
  source.onkeydown = e => {
    if (e.key !== 'Tab' || e.shiftKey) return;
    e.preventDefault();
    source.setRangeText('  ',source.selectionStart,source.selectionEnd,'end');
    source.dispatchEvent(new Event('input'));
  };
  function start(run: boolean) {
    if (source.value !== current.source) update();
    if (current.program) load(current.assembly!,current,run);
  }
  button('source-run').onclick = () => start(true);
  button('source-debug').onclick = () => start(false);
  button('transfer').onclick = () => {
    if (source.value !== current.source) update();
    if (!current.program) return;
    if (asm.value && asm.value !== current.assembly && !confirm('Replace your EmberASM draft with the compiled program? Save your edits to a slot first to keep them.')) return;
    asm.value = current.assembly!;
    asm.dispatchEvent(new Event('input'));
    transferred = current;
    get('asm-status').textContent = 'Linked to Ember source · Editing EmberASM removes source mappings.';
    get('tab-reference').click();
  };
  asm.addEventListener('input', () => { transferred = undefined; });
  function mobile(inspect: boolean) {
    workspace.classList.toggle('secondary',inspect);
    button('primary').setAttribute('aria-pressed',String(!inspect));
    button('secondary').setAttribute('aria-pressed',String(inspect));
    if (inspect) refresh();
    else if (!get('runtime').hidden) { activeRow?.classList.remove('active'); activeRow = undefined; trace(); }
  }
  button('primary').onclick = () => mobile(false);
  button('secondary').onclick = () => mobile(true);
  function resize(percent: number) {
    const width = String(Math.max(35,Math.min(65,Math.round(percent))));
    workspace.style.setProperty('--left',width+'%');
    split.setAttribute('aria-valuenow',width);
    save('split',width);
    refresh();
  }
  split.onpointerdown = e => split.setPointerCapture(e.pointerId);
  split.onpointermove = e => {
    if (!split.hasPointerCapture(e.pointerId)) return;
    const bounds = workspace.getBoundingClientRect();
    resize(100*(e.clientX-bounds.left)/bounds.width);
  };
  split.onkeydown = e => {
    if (!['ArrowRight','ArrowLeft'].includes(e.key)) return;
    e.preventDefault();
    resize(Number(split.getAttribute('aria-valuenow'))+(e.key==='ArrowRight'?2:-2));
  };
  resize(Number(read('split')) || 52);
  renumber();
  update();
  function workspaceChanged(id: string) {
    get('source-work').hidden = id !== 'tab-code';
    get('asm-work').hidden = id !== 'tab-reference';
    get('runtime').hidden = id !== 'tab-debugger';
    button('primary').textContent = id === 'tab-debugger' ? 'Program & IO' : 'Editor';
    button('secondary').textContent = id === 'tab-debugger' ? 'EmberCPU' : id === 'tab-code' ? 'Compiler' : 'Reference';
    mobile(false);
    if (id !== 'tab-debugger') save('workspace',id);
    if (id === 'tab-debugger') { activeRow?.classList.remove('active'); activeRow = undefined; trace(); }
  }
  function showListing() {
    listing.replaceChildren();
    activeRow = undefined;
    button('show-source').hidden = !snapshot;
    button('show-source').setAttribute('aria-pressed',String(showSource));
    button('show-asm').setAttribute('aria-pressed',String(!showSource));
    const points = new Map<number,number>();
    pcLines.forEach((line,pc) => {
      const index = showSource ? snapshot!.locations[pc].line-1 : line;
      if (!points.has(index)) points.set(index,pc);
    });
    const identifiers = new Map<number,Tree[]>();
    if (showSource && snapshot?.analysis) {
      for (const node of snapshot.analysis.bindings.keys()) {
        if (node.kind !== 'Name') continue;
        const list = identifiers.get(node.line) ?? [];
        list.push(node);
        identifiers.set(node.line,list);
      }
    }
    (showSource ? snapshot!.source : assembly).split('\n').forEach((line,i) => {
      const pc = points.get(i);
      const el = create('button','','instruction');
      const code = create('code');
      let cursor = 0;
      for (const ref of (identifiers.get(i+1) ?? []).sort((a,b)=>a.start-b.start)) {
        const name = create('u',ref.text);
        name.onmouseenter = () => {
          const variable = snapshot!.analysis!.bindings.get(ref)!;
          const pc = sourcePC(snapshot!,cpu);
          const value = pc >= variable.from && pc < variable.until
            ? inspectValue(variable.type,(cpu.register_f()>>>0)+variable.offset) : 'out of scope';
          name.title = variable.node.text + ': ' + variable.type + ' = ' + value + ' ' + location(variable);
        };
        code.append(line.slice(cursor,ref.col-1), name);
        cursor = ref.col-1+ref.text.length;
      }
      code.append(line.slice(cursor));
      el.append(create('span',String(showSource ? i+1 : pc ?? '')),code);
      if (pc === undefined) el.disabled = true;
      else {
        el.title = 'Toggle breakpoint at PC ' + pc;
        el.setAttribute('aria-pressed',String(breaks.has(pc)));
        el.onclick = () => {
          if (breaks.has(pc)) breaks.delete(pc); else breaks.add(pc);
          el.setAttribute('aria-pressed',String(breaks.has(pc)));
        };
      }
      listing.append(el);
    });
    trace();
  }
  button('show-source').onclick = () => { showSource = true; showListing(); };
  button('show-asm').onclick = () => { showSource = false; showListing(); };
  function inspectValue(t: Ty, address: number): string {
    const word = t.narrow ? cpu.memory_byte(address) : cpu.memory_read(address)>>>0;
    if (t.callable) return [...snapshot!.analysis!.functions.values()].find(fn=>fn.entry===word)?.node.text ?? 'fn @ '+word;
    if (t.slice) return '@'+word+' · size '+(cpu.memory_read(address+4)>>>0);
    if (t.array) {
      if (t.element!.array || t.element!.size !== 1) return '@'+address+' · size '+t.length;
      const items = Array.from({length:Math.min(t.length!,6)},(_,i)=>displayWord(t.element!,t.element!.narrow ? cpu.memory_byte(address+i) : cpu.memory_read(address+i*t.stride)));
      return '['+items.join(', ')+(t.length!>6 ? ', …' : '')+']';
    }
    return displayWord(t,word);
  }
  function trace() {
    if (get('runtime').hidden) return;
    let pc = cpu.pc()>>>0, f = cpu.register_f()>>>0;
    const origin = snapshot ? sourcePC(snapshot,cpu) : pc;
    const span = snapshot?.locations[origin];
    const index = showSource && span ? span.line-1 : pcLines[pc];
    const row = listing.children[index] as HTMLElement | undefined;
    if (row !== activeRow) {
      activeRow?.classList.remove('active');
      activeRow = row;
      if (row) {
        row.classList.add('active');
        const top = row.offsetTop;
        if (top < listing.scrollTop || top + row.offsetHeight > listing.scrollTop+listing.clientHeight) {
          listing.scrollTop = top - listing.clientHeight/2;
        }
      }
    }
    const info = get('trace-info');
    info.textContent = 'PC ' + pc + (span ? ' · Line ' + span.line : '');
    if (locals.hidden) return;
    pc = origin;
    const functions = snapshot?.analysis && [...snapshot.analysis.functions.values()];
    const rows: string[] = [];
    if (functions) {
      const raw = functions.find(fn=>fn.entry <= pc && pc < fn.end && fn.node.children.at(-1)?.kind === 'AsmBody');
      if (raw) rows.push(raw.node.text+'()    asm fn · arguments in registers / stack');
      while (f >= STACK_BOTTOM && f <= MEMORY_BYTES - 8) {
        const fn = functions.find(fn => fn.frame <= pc && pc < fn.exit);
        if (!fn) break;
        rows.push(fn.node.text + '()    F = ' + f);
        for (const v of fn.variables) {
          if (pc >= v.from && pc < v.until) rows.push('  ' + v.node.text + ': ' + v.type + ' = ' + inspectValue(v.type,f+v.offset) + '    ' + location(v));
        }
        const parent = cpu.memory_read(f)>>>0;
        if (parent <= f) break;
        pc = (cpu.memory_read(f+4)>>>0)-4;
        f = parent;
      }
    }
    for (const [name,g] of snapshot?.analysis?.globals ?? []) {
      const addr = snapshot?.program?.symbols.get('__VAR_' + name.toUpperCase());
      if (addr !== undefined) rows.push('static ' + name + ': ' + g.declared + ' = ' + inspectValue(g.declared!,addr));
    }
    const text = rows.join('\n') || (functions ? 'No active source frame at this instruction.' : 'Load a compiled Ember program to see locals.');
    if (locals.textContent !== text) locals.textContent = text;
  }
  return {
    workspaceChanged, trace, breaks,
    initial: read('workspace') ?? (read('program.draft') === null ? 'tab-code' : 'tab-reference'),
    sourceBuild: () => current,
    compiled: () => transferred,
    snapshot(text: string, mapping: LineAddresses, build?: Build, reset = false) {
      assembly = text;
      snapshot = build;
      pcLines = [];
      mapping.forEach((r,i) => { if (r) for (let pc=(r.start+3)&~3;pc<=r.end;pc+=4) pcLines[pc] = i; });
      if (!reset) { breaks.clear(); showSource = !!build; }
      showListing();
    },
  };
}
