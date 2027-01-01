// Same Yjs wire format as the native Yrs client (ide/src/share.rs).
import * as Y from 'yjs';
import { Network, packet, random } from '../web/peer-net.js';
import { firstSource, fork, maxBytes, maxFiles, validated, type Workspace } from './storage.js';

type Cursor = { path: string; start: number; end: number };
type Peer = Cursor & { name: string; color: string };
type Presence = { name: string; path: string; away: boolean;
  ranges: { anchor: Y.RelativePosition; head: Y.RelativePosition }[] };
type Host = { status(label: string): void; error(message: string): void; peers?(people: Peer[]): void };
const vector = 1, update = 2, presence = 3;
const typing = Symbol('typing'), remote = Symbol('remote');
const board = 'board.toml';
const colors = ['#64d8cb','#ff979d','#b39bff','#ffc56e','#70b7ff','#df91cd','#93d472','#ffa57d'];
const encoder = new TextEncoder(), decoder = new TextDecoder();

// Retain the unchanged span on each side so concurrent edits, undo and cursors
// use stable positions. Yjs and the GPUI selection bridge both count UTF-16.
function change(text: Y.Text, value: string) {
  const old = text.toString();
  if (old === value) return;
  let start = 0, a = old.length, b = value.length;
  while (start < a && start < b && old[start] === value[start]) start++;
  while (a > start && b > start && old[a-1] === value[b-1]) { a--; b--; }
  if (start && /[\uDC00-\uDFFF]/.test(old[start] ?? '')) start--;
  if (/[\uDC00-\uDFFF]/.test(old[a] ?? '')) { a++; b++; }
  if (a > start) text.delete(start,a-start);
  if (b > start) text.insert(start,value.slice(start,b));
}

export class SharedDocument {
  readonly doc = new Y.Doc();
  private paths = this.doc.getMap<string>('paths');
  private meta = this.doc.getMap<string>('project');
  private empty = this.doc.getMap<boolean>('folders');
  private undo = new Map<string,Y.UndoManager>();
  private queued: Uint8Array[] = [];
  private bytes = 0;
  private changed = false;
  state?: Workspace;

  constructor(send: (bytes: Uint8Array) => void) {
    this.doc.on('update', (bytes: Uint8Array, origin: unknown) => {
      if (origin !== remote) send(bytes);
      if (origin === remote || origin instanceof Y.UndoManager) this.changed = true;
    });
  }

  sync(source: Workspace) {
    const state = validated(source);
    const {files,entry,dirs} = state;
    const removed = [...this.paths].filter(([key]) => !Object.hasOwn(files,key.slice(1)));
    const added = Object.keys(files).filter(p => p !== board && !this.paths.has('/'+p));
    this.doc.transact(() => {
      for (const [key] of removed) this.paths.delete(key);
      // Keep the document identity for an unambiguous rename.
      if (removed.length === 1 && added.length === 1) {
        const id = removed[0][1];
        if (files[added[0]] === this.doc.getText(id).toString()) this.paths.set('/'+added[0],id);
      }
      for (const [path,value] of Object.entries(files)) {
        if (path === board) continue;
        let id = this.paths.get('/'+path);
        if (!id) this.paths.set('/'+path,id = random(12));
        const text = this.doc.getText(id);
        if (this.state && !this.undo.has(id))
          this.undo.set(id,new Y.UndoManager(text,{trackedOrigins:new Set([typing])}));
        change(text,value);
      }
      // Files imply parent directories. Track only empty folders as an
      // extension, so desktop peers can keep deriving their directories.
      const empty = new Set(dirs);
      for (const path of [...dirs,...Object.keys(files)]) {
        const slash = path.lastIndexOf('/');
        if (slash >= 0) empty.delete(path.slice(0,slash));
      }
      for (const path of this.empty.keys()) if (!empty.has(path)) this.empty.delete(path);
      for (const path of empty) if (!this.empty.has(path)) this.empty.set(path,true);
      if (files[board] === undefined) this.meta.delete('board');
      else if (files[board] !== this.meta.get('board')) this.meta.set('board',files[board]);
      const root = entry ? '/'+entry : '';
      if (this.meta.get('entry') !== root) this.meta.set('entry',root);
    },this.state ? typing : null);
    this.state = state;
  }

  history(path: string, redo: boolean) {
    const id = this.paths.get('/'+path);
    if (!id) return false;
    const manager = this.undo.get(id);
    if (redo) manager?.redo(); else manager?.undo();
    return true;
  }

  // A network callback may land between a keystroke and the next GPUI tick.
  // Merge on that tick, so any intervening keystroke edits the correct base.
  receive(data: Uint8Array) {
    if ((this.bytes += data.byteLength) > 32_000_000 || this.queued.length >= 2048)
      throw Error('Too many pending workspace changes.');
    this.queued.push(data);
  }

  poll(): Workspace | undefined {
    if (!this.changed && !this.queued.length) return;
    const before = new Map(this.paths);
    for (const bytes of this.queued) Y.applyUpdate(this.doc,bytes,remote);
    this.queued = [];
    this.bytes = 0;
    if (!this.changed || !this.meta.has('entry')) return;
    this.changed = false;
    const files: Record<string,string> = Object.create(null);
    const byId = new Map<string,string>();
    if (this.paths.size > maxFiles || this.empty.size > 5000) throw Error('Shared workspace too large.');
    let size = 0;
    for (const [key,id] of this.paths) {
      if (!key.startsWith('/') || key === '/'+board || typeof id !== 'string' ||
          !/^[a-f0-9]{24}$/.test(id) || byId.has(id)) throw Error('Invalid shared file.');
      const path = key.slice(1);
      const text = this.doc.getText(id);
      if ((size += text.length) > maxBytes) throw Error('Shared workspace too large.');
      files[path] = text.toString();
      byId.set(id,path);
    }
    const raw = this.meta.get('board');
    if (raw !== undefined) files[board] = raw;
    const root = this.meta.get('entry')!;
    const entry = root.startsWith('/') ? root.slice(1) : '';
    const moved = (path: string) => byId.get(before.get('/'+path) ?? '') ?? path;
    const previous = this.state;
    return this.state = validated({files,entry,dirs:[...this.empty.keys()],
      active: previous ? moved(previous.active) : entry || firstSource(Object.keys(files).sort()),
      tabs: previous?.tabs.map(moved) ?? [],
      breaks: previous?.breaks?.map(([path,line]) => [moved(path),line])});
  }

  range(cursor: Cursor) {
    const id = this.paths.get('/'+cursor.path);
    if (!id) return;
    const text = this.doc.getText(id);
    const at = (n: number) => Y.createRelativePositionFromTypeIndex(text,Math.min(n,text.length));
    return {anchor:at(cursor.start),head:at(cursor.end)};
  }

  offset(path: string, pos: Y.RelativePosition) {
    try {
      const absolute = Y.createAbsolutePositionFromRelativePosition(Y.createRelativePositionFromJSON(pos),this.doc);
      const id = this.paths.get('/'+path);
      if (absolute && id && absolute.type === this.doc.getText(id)) return absolute.index;
    } catch { /* A peer may reference text no longer in this workspace. */ }
    return 0;
  }
}

function displayName(value: string) {
  return Array.from(value.replace(/\p{Cc}/gu,'').trim()).slice(0,28).join('') || 'Guest';
}

export class Session {
  readonly net: Network;
  readonly shared = new SharedDocument(bytes => this.broadcast(packet(update,bytes)));
  readonly peers = new Map<string, Presence>();
  status = 'Connecting…';
  ended = false;
  private tick: number;
  private pending = 0;
  private cursor: Cursor = {path:'',start:0,end:0};

  constructor(readonly owner: boolean, readonly secret: string, public name: string,
              private render: () => void, private paint: () => void, initial?: Workspace) {
    this.net = new Network({
      open: id => { this.sendVector(id); this.announce(); },
      change: status => { if (status !== this.status) { this.status = status; render(); } },
      gone: id => { this.peers.delete(id); paint(); render(); },
      message: (id,bytes) => this.message(id,bytes),
      ended: () => this.end('The host ended this session.'),
    }, owner);
    if (initial) this.shared.sync(initial);
    this.tick = window.setInterval(() => {
      for (const id of this.net.links.keys()) this.sendVector(id);
      this.announce();
    },15_000);
    void this.net.start(secret).catch(() => this.end('Could not connect.'));
  }

  private broadcast(bytes: Uint8Array) {
    for (const link of this.net.links.values()) link.send(bytes);
  }

  private sendVector(id: string) {
    this.net.links.get(id)?.send(packet(vector,Y.encodeStateVector(this.shared.doc)));
  }

  private message(id: string, bytes: Uint8Array) {
    if (this.ended) return;
    const data = bytes.subarray(1);
    try {
      if (bytes[0] === vector) {
        const diff = Y.encodeStateAsUpdate(this.shared.doc,data);
        if (diff.length > 2) this.net.links.get(id)?.send(packet(update,diff));
        this.announce();
      } else if (bytes[0] === update) {
        this.shared.receive(data);
      } else if (bytes[0] === presence && data.length <= 32_000) {
        const p: Presence = JSON.parse(decoder.decode(data));
        if (typeof p.name !== 'string' || typeof p.path !== 'string' || !Array.isArray(p.ranges)) return;
        p.name = displayName(p.name);
        p.path = p.path.startsWith('/') ? p.path.slice(1,1025) : '';
        this.peers.set(id,p);
        this.paint();
        this.render();
      }
    } catch {
      if (bytes[0] === update) this.end('Could not sync this workspace.');
    }
  }

  announce(cursor?: Cursor) {
    if (cursor) this.cursor = cursor;
    if (this.pending || this.ended || !this.shared.state) return;
    this.pending = window.setTimeout(() => {
      this.pending = 0;
      // Never publish a local reference or an editor tab outside this room.
      const path = Object.hasOwn(this.shared.state!.files,this.cursor.path) ? '/'+this.cursor.path : '';
      const range = path && this.shared.range(this.cursor);
      this.broadcast(packet(presence,encoder.encode(JSON.stringify({
        path, name:this.name, ranges:range ? [range] : [], away:document.hidden,
      }))));
    },50);
  }

  people(): Peer[] {
    const ids = [this.net.id,...this.net.links.keys()].sort();
    return [...this.peers].flatMap(([id,p]) => {
      const range = p.ranges[0];
      if (p.away || !range || !this.shared.state || !Object.hasOwn(this.shared.state.files,p.path)) return [];
      return [{name:p.name,path:p.path,color:colors[ids.indexOf(id)] ?? colors[0],
        start:this.shared.offset(p.path,range.anchor),end:this.shared.offset(p.path,range.head)}];
    });
  }

  end(reason?: string) {
    if (this.ended) return;
    this.ended = true;
    this.net.close(this.owner && !reason);
    clearInterval(this.tick);
    clearTimeout(this.pending);
    this.peers.clear();
    this.paint();
    this.shared.doc.destroy();
    if (reason) { this.status = reason; this.render(); }
  }
}

export function createShare(host: Host) {
  const invite = /^#share=([a-f0-9]{64})$/.exec(location.hash)?.[1];
  const dialog = document.createElement('dialog');
  dialog.id = 'sharing';
  dialog.setAttribute('aria-labelledby','room-title');
  dialog.innerHTML = `
    <style>
      #sharing { color:#dce2ee; background:#171b24; border:1px solid #394152; border-radius:8px; padding:18px; width:min(390px,84vw); font:14px/1.5 system-ui,sans-serif }
      #sharing::backdrop { background:color-mix(in srgb, var(--shell) 47%, transparent) }
      #sharing h2 { font-size:16px; margin:0 0 12px }
      #sharing :is(input,button) { color:inherit; border:1px solid #394152; background:#222936; padding:7px 10px; font:inherit; border-radius:4px }
      #sharing input { background:#10141d; width:100%; box-sizing:border-box; margin:5px 0 }
      #sharing button { cursor:pointer }
      #sharing button:hover { background:#343e51 }
      #sharing button.primary { color:#83e2c2; background:#1e403b; border-color:#326055 }
      #sharing footer { display:flex; flex-wrap:wrap; justify-content:flex-end; gap:8px; margin-top:16px }
      #sharing ul { list-style:none; margin:0; padding:0; overflow-wrap:anywhere; max-height:26vh; overflow:auto }
      #sharing [role=status] { color:#ffac88 }
    </style>
    <h2 id="room-title"></h2>
    <label>Display name<input id="peer-name" maxlength="28" autocomplete="off"></label>
    <p id="room-detail"></p>
    <div id="room-link"><label>Invitation link<input readonly id="invite-link"></label></div>
    <p id="room-status" role="status"></p>
    <ul id="peer-list"></ul>
    <footer>
      <button id="room-stop"></button>
      <button id="room-close">Close</button>
      <button id="room-fork">Fork locally</button>
      <button id="room-copy" class="primary">Copy link</button>
      <button id="room-start" class="primary"></button>
    </footer>`;
  document.body.append(dialog);
  const el = (id: string) => dialog.querySelector<HTMLElement>('#'+id)!;
  const name = el('peer-name') as HTMLInputElement;
  const link = el('invite-link') as HTMLInputElement;
  const status = el('room-status');
  let session: Session | undefined, current: Workspace | undefined;
  let lastStatus = 'Share';
  try { name.value = localStorage.getItem('ember.displayName') ?? ''; } catch {}
  if (!name.value) name.value = 'Guest '+random(2).toUpperCase();

  function render() {
    const active = !!session, ready = !!session?.shared.state;
    const online = active && ready && !session?.status;
    const count = (session?.peers.size ?? 0) + 1;
    const label = session?.ended ? 'Ended' : online ? count+' online' :
      ready && session?.status ? 'Reconnecting…' : active ? 'Sharing…' : 'Share';
    if (lastStatus !== label) host.status(lastStatus = label);
    if (session?.ended && !dialog.open) dialog.showModal();
    if (!dialog.open) return;
    el('room-title').textContent = invite && !active ? 'Join shared workspace' : 'Share workspace';
    el('room-detail').textContent = invite
      ? 'Your edits are visible to everyone in the session. Fork to keep an independent copy in this browser.'
      : 'Anyone with the link can view and edit all files. Keep this tab open. Stop sharing to revoke the link.';
    if (session && !session.ended && session.status && invite) {
      el('room-detail').textContent = ready
        ? 'Keep editing in this tab. Changes will merge when the connection returns. Fork to keep a separate copy before leaving.'
        : 'Retrying automatically. Check the link with the host if this continues.';
    }
    status.textContent = session?.status || (active ? ready ? count+' online' : 'Receiving workspace…' : '');
    el('room-link').hidden = el('room-copy').hidden = !online;
    el('room-fork').hidden = !invite || !ready;
    el('room-start').hidden = active;
    el('room-start').textContent = invite ? 'Join' : 'Start sharing';
    el('room-stop').hidden = !active && !invite;
    el('room-stop').textContent = invite ? ready ? 'Leave' : 'Back to my workspace' : 'Stop sharing';
    el('room-close').hidden = !!invite && !ready;
    el('peer-list').replaceChildren();
    for (const [id,p] of session?.peers ?? []) {
      const item = document.createElement('li');
      item.textContent = p.name+' · '+(p.path || 'Workspace')+' · '+(p.away ? 'away' : session?.net.links.get(id)?.transport);
      el('peer-list').append(item);
    }
  }

  function show() {
    if (!dialog.open) dialog.showModal();
    render();
  }
  function remember() {
    name.value = displayName(name.value);
    try { localStorage.setItem('ember.displayName', name.value); } catch {}
    if (session) { session.name = name.value; session.announce(); }
  }
  function exit(hash = '') {
    session?.end();
    session = undefined;
    if (invite) {
      history.replaceState(null,'',location.pathname+location.search+hash);
      location.reload();
    } else {
      link.value = '';
      dialog.close();
      render();
    }
  }
  const paint = () => host.peers?.(session?.people() ?? []);
  name.onchange = remember;
  el('room-start').onclick = () => {
    if (session || (!invite && !current)) return;
    remember();
    const secret = invite || random(32);
    try {
      session = new Session(!invite,secret,name.value,render,paint,invite ? undefined : current);
      link.value = new URL('../',import.meta.url).href+'#share='+secret;
      render();
    } catch (e) { status.textContent = String(e); }
  };
  el('room-copy').onclick = async () => {
    try {
      await navigator.clipboard.writeText(link.value);
      el('room-copy').textContent = 'Copied';
      setTimeout(() => el('room-copy').textContent = 'Copy link',1600);
    } catch { link.select(); status.textContent = 'Select and copy the link above.'; }
  };
  el('room-fork').onclick = () => {
    if (!invite || !session?.shared.state) return;
    try { exit(fork(session.shared.state)); }
    catch { status.textContent = 'Could not save the fork. Check storage space or download a ZIP.'; }
  };
  el('room-close').onclick = () => dialog.close();
  el('room-stop').onclick = () => {
    if (!invite || !session?.shared.state || confirm('Leave this session? Fork first to keep a copy.')) exit();
  };
  dialog.oncancel = e => { if (invite && !session?.shared.state) { e.preventDefault(); exit(); } };
  for (const event of ['keydown','keyup','keypress']) dialog.addEventListener(event,e => e.stopPropagation());
  document.addEventListener('visibilitychange',() => {
    if (!document.hidden) session?.net.resume();
    session?.announce();
  });
  window.addEventListener('online', () => session?.net.resume());
  window.addEventListener('pageshow', () => session?.net.resume());
  window.addEventListener('pagehide',e => { if (!e.persisted) session?.net.close(); });

  return {
    get active() { return !!invite || !!session; },
    join() { if (invite) show(); },
    toggle(state: Workspace) { current = state; show(); },
    select(cursor: Cursor) { session?.announce(cursor); },
    history(path: string, redo: boolean) {
      return !!session && !session.ended && session.shared.history(path,redo);
    },
    save(state: Workspace) {
      current = state;
      if (session?.shared.state) {
        if (session.ended) session.shared.state = state;
        else { session.shared.sync(state); session.announce(); }
      }
      return !!invite;
    },
    poll() {
      if (!session || session.ended) return;
      try {
        const initial = !session.shared.state;
        const state = session.shared.poll();
        if (!state) return;
        if (initial) {
          dialog.close();
          session.announce();
        }
        paint();
        render();
        return state;
      } catch (e) {
        session.end('Could not apply changes. Sharing stopped.');
        host.error(e instanceof Error ? e.message : 'Invalid shared workspace.');
      }
    },
  };
}
