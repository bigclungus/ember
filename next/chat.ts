// The browser's chat view is isolated from canvas keyboard handling.
// Reuse the web relay, scope picker, Markdown and agent loop without Monaco.
import type { Workspace } from './storage.js';

export interface Edit {
  path: string;
  original: string | null;
  changed: string;
  start: number;
  end: number;
  after: string;
}
type Selection = {path:string; start:number; end:number; diagnostics:string};
type View = {
  update(workspace:Workspace, selection:Selection):void;
  show():void;
};
interface Bridge {
  attach(view:View):void;
  close():void;
  reveal(file:{path:string}):void;
  write(edit:Edit,signal:AbortSignal):Promise<void>;
}
declare global {
  interface Window {emberChat?:Bridge}
}

export function createDock(enqueue:(message:unknown)=>void) {
  let frame:HTMLIFrameElement | undefined;
  let view:View | undefined;
  let workspace:Workspace | undefined;
  let selection:Selection={path:'',start:0,end:0,diagnostics:''};
  let serial = 0;
  const edits = new Map<number,{resolve:()=>void; reject:(err:Error)=>void}>();
  const sync = () => {
    if (workspace && view) view.update(workspace,selection);
  };
  const reset = () => {
    for (const edit of edits.values()) edit.reject(Error('Workspace closed'));
    edits.clear();
    frame?.remove();
    view=frame=undefined;
    window.emberChat=undefined;
  };
  const bridge:Bridge={
    attach(v){view=v; sync(); if (!frame?.hidden) v.show();},
    close(){enqueue({chat:false});},
    reveal(file){enqueue({reveal:file.path});},
    write(edit,signal){
      return new Promise<void>((resolve,reject)=>{
        signal.throwIfAborted();
        const id=++serial;
        const cancel=()=>{edits.delete(id);reject(Error('Stopped'));};
        signal.addEventListener('abort',cancel,{once:true});
        edits.set(id,{
          resolve(){signal.removeEventListener('abort',cancel);resolve();},
          reject(e){signal.removeEventListener('abort',cancel);reject(e);},
        });
        enqueue({edit:{...edit,id}});
      });
    },
  };
  return {
    reset,
    save(state:Workspace){workspace=state;sync();},
    select(value:Selection){selection=value;sync();},
    valid(id:number){return edits.has(id);},
    result({id,error}:{id:number;error:string}){
      const edit=edits.get(id);
      edits.delete(id);
      if(error)edit?.reject(Error(error));else edit?.resolve();
    },
    toggle(show:boolean) {
      if (!show) {if(frame)frame.hidden=true;return;}
      if(!frame){
        window.emberChat=bridge;
        frame=document.createElement('iframe');
        frame.title='Ember assistant';
        frame.style.cssText='position:fixed;z-index:3;right:0;top:46px;border:0;width:min(415px,100vw);height:calc(100% - 72px);background:#171b24';
        frame.src='./chat.html'+new URL(import.meta.url).search;
        document.body.append(frame);
      }
      frame.hidden=false;
      queueMicrotask(()=>view?.show());
    },
  };
}

class Source {
  constructor(readonly path:string, readonly text:string, readonly version:number){}
  getValue(){return this.text;}
  getLanguageId(){return /\.(s|asm|emberasm)$/i.test(this.path)?'emberasm':this.path.endsWith('.toml')?'toml':this.path.endsWith('.ts')?'typescript':'ember';}
  getVersionId(){return this.version;}
  getLinesContent(){return this.text.split(/\r?\n/);}
  getOffsetAt(at:{offset:number}){return at.offset;}
  getValueInRange(sel:{start:number;end:number}){return this.text.slice(sel.start,sel.end);}
}

async function mount(bridge:Bridge) {
  for(const el of document.querySelectorAll<HTMLElement>('[data-icon]')){
    const i=document.createElement('i');
    i.className='codicon codicon-'+el.dataset.icon;
    el.prepend(i);
    if(el.title)el.setAttribute('aria-label',el.title);
  }
  const url=new URL('../ide-chat.js',import.meta.url);
  url.search=new URL(import.meta.url).search;
  const {createChat}=await import(url.href);
  let selection:Selection, workspace:Workspace;
  let revision=0;
  let models=new Map<string,Source>();
  const chat=document.getElementById('chat')!;
  const editor={
    getModel:()=>models.get(workspace?.active),
    getSelection(){
      const code=editor.getModel()?.text;
      if (!code || selection?.path!==workspace.active) return null;
      const {start,end}=selection;
      return {start,end,isEmpty:()=>start===end, getStartPosition:()=>({offset:start}),
        startLineNumber:code.slice(0,start).split('\n').length, endLineNumber:code.slice(0,end).split('\n').length};
    },
  };
  const assistant=createChat(undefined,{
    files:()=>Array.from(models.values(),model=>({path:'/'+model.path,model,editable:true})),
    editor:()=>editor,
    tabs:()=>workspace.tabs.filter(p=>models.has(p)).map(p=>'/'+p),
    entry:()=>workspace.entry?'/'+workspace.entry:'',
    diagnostics:()=>selection.diagnostics,
    open:()=>{chat.hidden=false;},
    close:bridge.close,
    reveal:bridge.reveal,
    applyEdit:bridge.write,
  });
  bridge.attach({
    update(state,sel){
      if(workspace!==state){
        models=new Map(Object.entries(state.files).map(([path,text])=>{
          const old=models.get(path);
          return [path,old?.text===text?old:new Source(path,text,++revision)];
        }));
        workspace=state;
      }
      selection=sel;
      assistant.summary();
    },
    show:()=>assistant.open(editor),
  });
}

if (window.parent !== window && location.pathname.endsWith('/next/chat.html')) {
  const bridge=window.parent.emberChat;
  if (bridge) mount(bridge).catch(()=>{ document.body.textContent='Chat could not load. Reload the preview to retry.'; });
}
