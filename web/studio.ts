import { Libraries, readPins } from './github.js';
import { valueView } from './value.js';
import { displayWord, type Ty } from './types.js';
import { upgradeDeclarations } from './language.js';
import { readSetting, writeSetting } from './program-storage.js';
import { highlightEditor } from './syntax.js';
import { compile, ENTRY, validPath, sourceSpan, sourcePC, location, type Build } from './compiler.js';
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
  let main = source.value, active = ENTRY, dirty = false;
  let filesSaved = true;
  const files = new Map<string,string>();
  let libs = new Libraries(readPins(read('libraryPins')));
  const libraryBar = get('library-bar'), libraryInfo = get('library-info'), upgrade = button('update-libraries');
  const project = (set=libs) => set.files.size ? new Map([...files,...set.files]) : files;
  const values = valueView(()=>{
    if (dirty) update();
    return {main,files:project(),loading:!!current.missing};
  });
  let failure = '', libraryMessage = '', refreshing = false;
  const keyUrl = (key:string) => key.split('#')[0];
  const shortPath = (key:string) => key.replace('https://github.com/','').replace('.git#','');
  function persistPins() {
    if (!save('libraryPins',JSON.stringify([...libs.pins]))) libraryMessage = 'Could not save library revisions.';
  }
  async function fetchFile(build: Build) {
    try {
      await libs.load(build.missing!);
      if (current !== build || dirty) return;
      persistPins();
      update();
    } catch (error) {
      if (current !== build || dirty) return;
      failure = error instanceof Error ? error.message : String(error);
      showStatus();
    }
  }
  // Stage reachable dependencies together. A failed update or a newer
  // edit leaves the last working versions and the current draft untouched.
  upgrade.onclick = async () => {
    if (dirty) update();
    const before = current;
    const candidate = new Libraries();
    refreshing = true;
    showStatus();
    try {
      let next = compile(main,files);
      while (next.missing) {
        await candidate.load(next.missing);
        if (dirty || current !== before) return;
        next = compile(main,project(candidate));
      }
      if (next.error) throw next.error;
      const changed = [...candidate.pins].some(([url,pin])=>libs.pins.get(url)?.commit !== pin.commit);
      if (libs.files.has(active)) openFile(ENTRY);
      libs = candidate;
      libraryMessage = changed ? 'Libraries updated.' : 'Already up to date.';
      persistPins();
      update();
    } catch (error) {
      if (current===before && !dirty) libraryMessage = 'Update failed. '+(error instanceof Error ? error.message : String(error));
    } finally {
      refreshing = false;
      if (!dirty) showStatus();
    }
  };
  try {
    const entries = JSON.parse(read('files') ?? '[]');
    for (const [path,text] of entries) {
      if (typeof path === 'string' && path !== ENTRY && validPath(path) && typeof text === 'string')
        files.set(path,text);
    }
  } catch { filesSaved = false; }
  const picker = get('source-file') as HTMLSelectElement;
  const form = get('file-form') as HTMLFormElement;
  const path = get('file-path') as HTMLInputElement;
  const hint = get('file-hint');
  const positions = new Map<string,{start:number; end:number; top:number; left:number}>();
  let renaming = false;
  const numbers = get('numbers');
  const overlay = create('div','','source-mark');
  overlay.setAttribute('aria-hidden','true');
  const selection = create('div');
  overlay.append(selection);
  source.before(overlay);
  const repaint = highlightEditor(source,'source');
  highlightEditor(asm,'assembly');
  function showFiles() {
    const remotes = [...libs.files.keys()].filter(k=>k===active || current?.included.has(k)).sort();
    picker.replaceChildren(...[ENTRY,...[...files.keys()].sort(),...remotes].map(file=>{
      const option = create('option',file===ENTRY ? '/main.mbr' : shortPath(file));
      option.value = file;
      return option;
    }));
    picker.value = active;
    source.readOnly = libs.files.has(active);
    button('rename-file').hidden = button('delete-file').hidden = active === ENTRY || source.readOnly;
    get('file-bar').hidden = false;
    form.hidden = true;
    hint.hidden = active === ENTRY;
    if (source.readOnly) {
      const commit = libs.pins.get(keyUrl(active))!.commit;
      hint.textContent = 'Read only · '+shortPath(active)+' · commit '+commit.slice(0,12);
      return;
    }
    const path = active.replace(/(?:\/mod)?\.(?:mbr|ember)$/, '');
    if (path==='/lib' && active!==path) hint.textContent='Library root · use lib::name; in /main.mbr or leave that file empty to check the library.';
    else if (path!==active) {
      const parts=path.slice(1).split('/'), name=parts.pop()!;
      hint.textContent='Declare mod '+name+'; in '+(parts.join('::') || '/main.mbr')+' · use '+path.slice(1).replaceAll('/','::')+'::name;';
    } else hint.replaceChildren('Include with ',create('code','@!include('+active+')'));
  }
  function openFile(file: string) {
    if (file !== active) {
      if (active === ENTRY || files.has(active) || libs.files.has(active))
        positions.set(active,{start:source.selectionStart,end:source.selectionEnd,top:source.scrollTop,left:source.scrollLeft});
      active = file;
      source.value = file === ENTRY ? main : libs.files.get(file) ?? files.get(file)!;
      const pos = positions.get(file);
      source.setSelectionRange(pos?.start ?? 0,pos?.end ?? 0);
      source.scrollTop = pos?.top ?? 0;
      source.scrollLeft = pos?.left ?? 0;
      repaint();
      highlight();
      renumber();
      syncSelection();
    }
    showFiles();
    if (current && !dirty) showStatus();
  }
  picker.onchange = () => openFile(picker.value);
  function editPath(rename: boolean) {
    renaming = rename;
    path.value = rename ? active : '/';
    path.setCustomValidity('');
    button('save-path').textContent = rename ? 'Rename' : 'Create';
    form.hidden = false;
    get('file-bar').hidden = true;
    hint.hidden = false;
    hint.textContent = rename ? 'Update module paths or includes after renaming.' : 'Use an absolute project path, e.g. /math.mbr';
    path.focus();
    path.setSelectionRange(1,path.value.length);
  }
  button('new-file').onclick = () => editPath(false);
  button('rename-file').onclick = () => editPath(true);
  button('cancel-path').onclick = showFiles;
  path.oninput = () => path.setCustomValidity('');
  path.onkeydown = e => { if (e.key === 'Escape') showFiles(); };
  function changeFiles(next: string) {
    filesSaved = save('files',JSON.stringify([...files]));
    libraryMessage = '';
    dirty = true;
    openFile(next);
    update();
    source.focus();
  }
  form.onsubmit = e => {
    e.preventDefault();
    const file = path.value.trim();
    if (renaming && active === file) return showFiles();
    if (!validPath(file) || [ENTRY,"/main.mbr","/main.ember"].includes(file) || files.has(file)) {
      path.setCustomValidity(validPath(file) ? 'File already exists' : 'Use / followed by names like math.mbr');
      return path.reportValidity();
    }
    files.set(file,renaming ? source.value : '');
    if (renaming) { files.delete(active); positions.delete(active); }
    changeFiles(file);
  };
  button('delete-file').onclick = () => {
    if (active === ENTRY || source.readOnly || !confirm('Delete '+active+' and its contents?')) return;
    files.delete(active);
    positions.delete(active);
    changeFiles(ENTRY);
  };
  showFiles();
  function scroll() {
    numbers.style.transform = 'translateY(-' + source.scrollTop + 'px)';
    selection.style.transform = 'translate(' + -source.scrollLeft + 'px,' + -source.scrollTop + 'px)';
  }
  source.onscroll = scroll;
  function highlight(span?: Span) {
    selection.replaceChildren();
    if (!span || (span.file ?? ENTRY) !== active) return;
    selection.append(source.value.slice(0,span.start), create('mark',source.value.slice(span.start,span.end)), source.value.slice(span.end) + '\n');
    scroll();
  }
  function select(span: Span) {
    mobile(false);
    openFile(span.file ?? ENTRY);
    source.focus({preventScroll:true});
    source.setSelectionRange(span.start,span.end);
    source.scrollTop = Math.max(0, (span.line-3)*24);
    source.scrollLeft = Math.max(0, (span.col-8)*9);
    highlight();
  }
  function row(parent: HTMLElement, span: Span, tag: string, value: string) {
    span = sourceSpan(current,span);
    const el = create('button','','artifact');
    if (span.file) el.title = span.file + ' · Line ' + span.line;
    el.append(create('span',tag),create('code',value));
    el.onmouseenter = () => highlight(span);
    el.onmouseleave = () => highlight();
    el.onclick = () => select(span);
    marks.push([el,span]);
    parent.append(el);
  }
  function tree(parent: HTMLElement, n: Tree) {
    const args = n.typeParams ?? n.typeArgs;
    const annotation = activeStage === 'Mono' ? current.analysis?.types.get(n) ?? n.annotation : n.annotation;
    const text = n.text + (args ? '<' + args.join(', ') + '>' : '') + (annotation ? ' : ' + annotation : '');
    if (!n.children.length) return row(parent,n,n.kind,text);
    const branch = create('details');
    branch.open = activeStage !== 'Mono' || n.kind !== 'Function';
    const title = create('summary',n.kind + ' ' + text);
    const span = sourceSpan(current,n);
    if (span.file) title.title = span.file + ' · Line ' + span.line;
    if (span.file && ['IO','Static','Function'].includes(n.kind)) {
      const jump = create('button',span.file,'file-link');
      jump.onclick = e => { e.preventDefault(); select(span); };
      title.append(' ',jump);
    }
    title.onmouseenter = () => highlight(span);
    title.onmouseleave = () => highlight();
    marks.push([title,span]);
    branch.append(title);
    for (const child of n.children) tree(branch,child);
    parent.append(branch);
  }
  function showLayout(decl: Tree, t: Ty) {
    row(stage,decl,t.kind,t.name+' · '+t.bytes+' bytes');
    for (const shape of t.shapes) {
      if (shape.tag !== undefined) row(stage,decl,'tag '+shape.tag,shape.name);
      for (const f of shape.fields) row(stage,decl,'+'+f.offset,f.name+': '+f.type);
    }
  }
  function showStage() {
    const b = current;
    marks = [];
    highlight();
    stage.replaceChildren();
    for (const tab of stages) tab.setAttribute('aria-pressed',String(activeStage === tab.textContent));
    get('value-view').hidden = activeStage !== 'Value';
    stage.hidden = activeStage === 'Value';
    if (stage.hidden) return;
    if (activeStage === 'Tokens') {
      for (const token of b.tokens) if (token.kind !== 'end') {
        const at = sourceSpan(b,token);
        row(stage,token,(at.file ? at.file + ' ' : '') + at.line + ':' + at.col,token.kind.padEnd(12) + token.text);
      }
    } else if (activeStage === 'AST' && b.ast) tree(stage,b.ast);
    else if (activeStage === 'Types' && b.analysis) {
      for (const decl of b.analysis.records.values()) {
        const t = decl.declared!;
        if (t.params.length) row(stage,decl,t.kind,t.name+'<'+t.params.join(', ')+'> · see Mono for layouts');
        else showLayout(decl,t);
      }
      for (const [name,port] of b.analysis.ports) {
        row(stage,port.node,'IO',name + ': ' + b.analysis.types.get(port.node) + ' · ' + port.address + (port.width > 1 ? ' .. ' + (port.address+port.width-1) : ''));
      }
      for (const [name,g] of b.analysis.globals) {
        row(stage,g,'static',name + ': ' + g.declared + (b.program ? ' · ' + b.program.symbols.get(b.analysis.globalLabels.get(name)!.toUpperCase()) : ''));
      }
      for (const [name,fn] of b.analysis.functions) {
        row(stage,fn.node,fn.node.children.at(-1)?.kind === 'AsmBody' ? 'asm fn' : 'fn',name + ': ' + fn.type + (b.program ? ' · PC ' + fn.entry + ' .. ' + (fn.end-4) : ''));
        for (const v of fn.variables) row(stage,v.node,location(v),v.node.text + ': ' + v.type + ' · scope line ' + sourceSpan(b,v.scope).line + (b.program ? ' · PC [' + v.from + ', ' + v.until + ')' : ''));
      }
      stage.append(create('h3','Expressions'));
      for (const [expr,t] of b.analysis.types) {
        if (['Block','Function','Let','Parameter','IO','Discard','Struct','Enum','Init','Bind'].includes(expr.kind)) continue;
        row(stage,expr,t.name,b.source.slice(expr.start,expr.end).split('\n')[0]);
      }
    } else if (activeStage === 'Mono' && b.analysis) {
      stage.append(create('h3','Monomorphization'));
      for (const decl of b.analysis.records.values()) {
        const t = decl.declared!;
        if (!t.params.length) continue;
        row(stage,decl,'template',t.name+'<'+t.params.join(', ')+'>');
        for (const instance of t.specializations) showLayout(decl,instance);
      }
      if (!b.analysis.templates.size && stage.children.length===1)
        stage.append(create('p','Declare a generic function such as fn id<T>(x: T): T { x } and call id(42) to inspect its concrete version.'));
      for (const [name,template] of b.analysis.templates) {
        const copies = [...b.analysis.functions.values()].filter(fn=>fn.template === template);
        const cut = name.lastIndexOf('::');
        const method = cut>0 && b.analysis.records.has(name.slice(0,cut)) ? name.slice(cut+2) : '';
        const owner = method ? name.slice(0,cut) : name;
        const title = owner+'<'+template.typeParams!.join(', ')+'>'+(method ? '::'+method : '');
        row(stage,template,'template',title+' · '+copies.length+(copies.length===1?' instance':' instances'));
        for (const fn of copies) {
          tree(stage,fn.node);
          if (b.program) row(stage,fn.node,'EmberASM',fn.label+' · PC '+fn.entry+' .. '+(fn.end-4));
          for (const site of fn.sites) {
            const at = sourceSpan(b,site);
            row(stage,site,'use',fn.node.text+' · '+(at.file ? at.file+' ' : '')+at.line+':'+at.col);
          }
        }
      }
    } else if (activeStage === 'EmberASM' && b.assembly) {
      b.assembly.split('\n').forEach((line,i) => row(stage,b.lines[i],String(b.addresses[i]?.start ?? ''),line));
    } else if (activeStage === 'Machine' && b.program) {
      b.program.words.forEach((word,i) => row(stage,b.locations[i*4],String(i*4),'0x' + (word>>>0).toString(16).padStart(8,'0') + '   ' + (word>>>0)));
    }
    if (!stage.children.length) stage.append(create('p',b.error?.message ?? (b.library ? 'Compile an application to see executable code.' : 'No output yet.')));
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
      const match = (span.file ?? ENTRY) === active && span.line === line;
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
    dirty = false;
    current = compile(main,project());
    failure = '';
    values.clear();
    if (form.hidden && (libs.files.size || picker.children.length > files.size+1)) showFiles();
    if (current.missing) void fetchFile(current);
    showStatus();
    showStage();
    scroll();
  }
  function showStatus() {
    const {error, program} = current;
    const urls = new Set([...current.included].filter(path=>path.includes('#')).map(keyUrl));
    const waiting = current.missing && !failure;
    libraryBar.hidden = !current.missing && !urls.size;
    upgrade.disabled = refreshing || !!waiting;
    libraryInfo.textContent = refreshing ? 'Checking GitHub…' : libraryMessage ||
      (urls.size ? [...urls].map(url=>shortPath(url).replace(/\.git$/,'')+' @ '+libs.pins.get(url)?.commit.slice(0,8)).join(' · ') : 'GitHub libraries');
    notice.replaceChildren();
    notice.classList.toggle('error',!!error && !waiting);
    if (waiting) {
      notice.textContent = 'Loading '+shortPath(current.missing!)+'…';
    } else if (error) {
      const link = create('button',failure || error.message);
      link.onclick = () => select(error.at);
      notice.append(link);
      if (failure) {
        const retry = create('button','Retry','retry');
        retry.onclick = () => { libraryMessage=''; update(); };
        notice.append(' · ',retry);
      }
    } else if (current.library) {
      notice.textContent='Checked library · '+current.library;
    } else {
      const count = current.analysis!.functions.size;
      notice.textContent = 'Compiled · ' + program!.words.length + ' words · ' + count + (count === 1 ? ' function' : ' functions');
    }
    if (!error && active !== ENTRY && !current.included.has(active)) notice.append(' · '+active+' is not included');
    if (!saved || !filesSaved) notice.append(' · Draft could not be saved');
    for (const name of ['source-run','source-debug','transfer']) button(name).disabled = !!error || !program;
  }
  function renumber() {
    numbers.textContent = source.value.split('\n').map((_,i) => i+1).join('\n');
    scroll();
  }
  source.oninput = () => {
    if (source.readOnly) return;
    values.clear();
    libraryMessage = '';
    dirty = true;
    if (active === ENTRY) {
      main = source.value;
      saved = save('source',main);
    } else {
      files.set(active,source.value);
      filesSaved = save('files',JSON.stringify([...files]));
    }
    renumber();
    highlight();
    marks = [];
    stage.replaceChildren();
    notice.textContent = 'Compiling…';
    clearTimeout(timer);
    timer = setTimeout(update,160);
  };
  source.onkeydown = e => {
    if (source.readOnly || e.key !== 'Tab' || e.shiftKey) return;
    e.preventDefault();
    source.setRangeText('  ',source.selectionStart,source.selectionEnd,'end');
    source.dispatchEvent(new Event('input'));
  };
  function start(run: boolean) {
    if (dirty) update();
    if (current.program) load(current.assembly!,current,run);
  }
  button('source-run').onclick = () => start(true);
  button('source-debug').onclick = () => start(false);
  button('transfer').onclick = () => {
    if (dirty) update();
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
    const points = new Map<number,number[]>();
    pcLines.forEach((line,pc) => {
      const index = showSource ? snapshot!.locations[pc].line-1 : line;
      if (!points.has(index)) points.set(index,[pc]);
    });
    // The source has a single row per line, but each specialization owns
    // distinct instructions and local bindings for that same row.
    const identifiers = new Map<number,Map<number,Tree[]>>();
    if (showSource && snapshot?.analysis) {
      for (const fn of snapshot.analysis.functions.values()) {
        if (!fn.template && fn.node.kind !== 'Lambda') continue;
        const seen = new Set<number>();
        for (let pc=fn.entry;pc<fn.end;pc+=4) {
          const line = snapshot.locations[pc].line-1;
          const pcs = points.get(line)!;
          if (!seen.has(line) && pcs[0] !== pc) pcs.push(pc);
          seen.add(line);
        }
      }
      for (const node of snapshot.analysis.bindings.keys()) {
        if (node.kind !== 'Name') continue;
        const columns = identifiers.get(node.line) ?? new Map<number,Tree[]>();
        const list = columns.get(node.col) ?? [];
        list.push(node);
        columns.set(node.col,list);
        identifiers.set(node.line,columns);
      }
    }
    (showSource ? snapshot!.source : assembly).split('\n').forEach((line,i) => {
      const pcs = points.get(i);
      const el = create('button','','instruction');
      const code = create('code');
      let cursor = 0;
      const uses = [...(identifiers.get(i+1)?.values() ?? [])];
      for (const refs of uses.sort((a,b)=>a[0].start-b[0].start)) {
        const ref = refs[0];
        const name = create('u',ref.text);
        name.onmouseenter = () => {
          const pc = sourcePC(snapshot!,cpu);
          const variable = refs.map(r=>snapshot!.analysis!.bindings.get(r)!).find(v=>pc >= v.from && pc < v.until);
          if (!variable) { name.title = ref.text+' · out of scope'; return; }
          const value = inspectValue(variable.type,(cpu.register_f()>>>0)+variable.offset);
          name.title = variable.node.text + ': ' + variable.type + ' = ' + value + ' ' + location(variable);
        };
        code.append(line.slice(cursor,ref.col-1), name);
        cursor = ref.col-1+ref.text.length;
      }
      code.append(line.slice(cursor));
      const at = showSource && snapshot?.origins[i];
      el.append(create('span',String(at ? at.line : showSource ? i+1 : pcs?.[0] ?? '')),code);
      if (at) el.append(create('small',at.file,'file-label'));
      if (!pcs) el.disabled = true;
      else {
        el.title = 'Toggle breakpoint at PC ' + pcs.join(', ');
        const pressed = () => pcs.some(pc=>breaks.has(pc));
        el.setAttribute('aria-pressed',String(pressed()));
        el.onclick = () => {
          const remove = pressed();
          for (const pc of pcs) {
            if (remove) breaks.delete(pc); else breaks.add(pc);
          }
          el.setAttribute('aria-pressed',String(pressed()));
        };
      }
      listing.append(el);
    });
    trace();
  }
  button('show-source').onclick = () => { showSource = true; showListing(); };
  button('show-asm').onclick = () => { showSource = false; showListing(); };
  function inspectValue(t: Ty, address: number, level = 0): string {
    if (level >= 4) return '…';
    if (t.record) {
      const tag = t.kind === 'enum' ? cpu.memory_read(address)>>>0 : 0;
      const shape = t.shapes[tag];
      if (!shape) return 'invalid tag '+tag;
      const name = t.kind === 'enum' ? shape.name : t.kind === 'tuple' ? '' : t.name;
      if (shape.form === 'unit') return name;
      const named = shape.form === 'fields';
      const fields = shape.fields.slice(0,6).map(f=>(named ? f.name+': ' : '')+inspectValue(f.type,address+f.offset,level+1));
      if (shape.fields.length>6) fields.push('…');
      return name+(named ? ' { ' : '(')+fields.join(', ')+(named ? ' }' : t.kind==='tuple' && fields.length===1 ? ',)' : ')');
    }
    if (!t.size) return '0 bytes';
    const word = t.narrow ? cpu.memory_byte(address) : cpu.memory_read(address)>>>0;
    if (t.callable) return [...snapshot!.analysis!.functions.values()].find(fn=>fn.entry===word)?.node.text ?? 'fn @ '+word;
    if (t.slice) return '@'+word+' · size '+(cpu.memory_read(address+4)>>>0);
    if (t.array) {
      if (t.element!.aggregate || t.element!.size !== 1) return '@'+address+' · size '+t.length;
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
    const at = span && snapshot && sourceSpan(snapshot,span);
    info.textContent = 'PC ' + pc + (at?.file ? ' · ' + at.file : '') + (at ? ' · Line ' + at.line : '');
    const functions = snapshot?.analysis && [...snapshot.analysis.functions.values()];
    const instance = functions?.find(fn=>fn.template && fn.entry <= origin && origin < fn.end);
    if (instance) info.textContent += ' · '+instance.node.text;
    if (locals.hidden) return;
    pc = origin;
    const rows: string[] = [];
    if (functions) {
      const raw = functions.find(fn=>fn.entry <= pc && pc < fn.end && fn.node.children.at(-1)?.kind === 'AsmBody');
      if (raw) rows.push(raw.node.text+'()    asm fn · arguments in registers / stack');
      while (f >= STACK_BOTTOM && f <= MEMORY_BYTES - 8) {
        const fn = functions.find(fn => fn.frame <= pc && pc < fn.exit);
        if (!fn) break;
        rows.push(fn.node.text + '()    F = ' + f);
        const visible = new Map(fn.variables.filter(v=>pc>=v.from && pc<v.until).map(v=>[v.node.text,v]));
        for (const v of visible.values())
          rows.push('  ' + v.node.text + ': ' + v.type + ' = ' + inspectValue(v.type,f+v.offset) + '    ' + location(v));
        const parent = cpu.memory_read(f)>>>0;
        if (parent <= f) break;
        pc = (cpu.memory_read(f+4)>>>0)-4;
        f = parent;
      }
    }
    for (const [name,g] of snapshot?.analysis?.globals ?? []) {
      const addr = snapshot?.program?.symbols.get(snapshot.analysis!.globalLabels.get(name)!.toUpperCase());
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
