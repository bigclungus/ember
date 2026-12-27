import * as Y from 'yjs';
import type * as M from 'monaco-editor';
import { Network, random, packet } from './peer-net.js';

type Editor = M.editor.IStandaloneCodeEditor;
type Position = ReturnType<typeof Y.createRelativePositionFromTypeIndex>;
type Presence = {
  name: string; path: string; away: boolean;
  ranges: { anchor: Position; head: Position }[];
};
export type SharedProject = { files: Map<string,string>; entry: string };
interface Host {
  editor: Editor;
  lineHeight(): number;
  selected(): string;
  snapshot(): SharedProject;
  forkName(): string;
  fork(name: string): void;
  receive(project: SharedProject, initial: boolean, renames: Map<string,string>): void;
  allowed(path: string): boolean;
  jump(path: string, offset: number): void;
  notify(message: string): void;
  lock(on: boolean): void;
}
const enc = new TextEncoder(), dec = new TextDecoder();
const palette = ['#64d8cb','#ff979d','#b39bff','#ffc56e','#70b7ff','#df91cd','#93d472','#ffa57d'];
const $ = (id: string) => document.getElementById(id)!;
const dialog = () => $('sharing') as HTMLDialogElement;
const field = (id: string) => $(id) as HTMLInputElement;
const button = (id: string) => $(id) as HTMLButtonElement;
const board = '/board.toml';
const Wire = { vector: 1, update: 2, presence: 3 };
const remote = Symbol('remote');
const typing = Symbol('typing');
function change(text: Y.Text, value: string) {
  const old = text.toString();
  if (old === value) return;
  let start = 0, a = old.length, b = value.length;
  while (start < a && start < b && old[start] === value[start]) start++;
  while (a > start && b > start && old[a-1] === value[b-1]) { a--; b--; }
  if (start && /[\uDC00-\uDFFF]/.test(old[start] ?? '')) start--;
  if (/[\uDC00-\uDFFF]/.test(old[a] ?? '')) { a++; b++; }
  if (a > start) text.delete(start, a-start);
  if (b > start) text.insert(start, value.slice(start,b));
}

export function collaboration(host: Host, invite: string) {
  let session: Session | undefined;
  const name = field('peer-name');
  try { name.value = localStorage.getItem('ember.displayName') ?? ''; } catch {}
  if (!name.value) name.value = 'Guest ' + random(2).toUpperCase();
  function remember() {
    name.value = name.value.trim().slice(0,28) || 'Guest';
    try { localStorage.setItem('ember.displayName',name.value); } catch {}
    session?.presence();
  }
  name.onchange = remember;
  const label = $('share-label');
  const badges = $('share-badges');
  class Session {
    doc = new Y.Doc();
    ids = this.doc.getMap<string>('paths');
    meta = this.doc.getMap<string>('project');
    undoers = new Map<string,Y.UndoManager>();
    peers = new Map<string,Presence>();
    cursors = host.editor.createDecorationsCollection();
    tags: M.editor.IContentWidget[] = [];
    net: Network;
    interval: number;
    pending = 0;
    online = false;
    ready = false;
    ended = false;
    receiving = false;
    status = 'Connecting…';
    previous = new Map<string,string>();
    constructor(readonly owner: boolean, secret: string) {
      this.net = new Network({
        open: id => { this.sendVector(id); this.presence(); this.render(); },
        change: status => {
          if (this.status !== status) {
            this.status = status;
            this.online = !status;
            this.render();
          }
        },
        gone: id => { this.peers.delete(id); this.paint(); this.render(); },
        message: (id,bytes) => this.message(id,bytes),
        ended: () => {
          this.ended = true;
          this.peers.clear();
          this.paint();
          this.render();
          if (!dialog().open) dialog().showModal();
        },
      },owner);
      // Native clients and older web builds expect the original app-root URL.
      // Classic's base points at the app root for both assets and invitations.
      field('invite-link').value = new URL('./', document.baseURI).href + '#share=' + secret;
      if (owner) {
        this.sync();
        this.ready = true;
      }
      this.doc.on('update', (bytes: Uint8Array, origin: unknown) => {
        if (origin !== remote) this.broadcast(packet(Wire.update,bytes));
        if (origin === remote || origin instanceof Y.UndoManager) this.pull();
      });
      this.interval = window.setInterval(() => {
        for (const [id,link] of this.net.links) if (link.transport) this.sendVector(id);
        this.presence();
      }, 15000);
      void this.net.start(secret).catch(() => { this.status='Connection failed'; this.render(); });
    }
    broadcast(bytes: Uint8Array) {
      for (const link of this.net.links.values()) link.send(bytes);
    }
    sendVector(id: string) {
      this.net.links.get(id)?.send(packet(Wire.vector, Y.encodeStateVector(this.doc)));
    }
    message(id: string, bytes: Uint8Array) {
      if (this.ended) return;
      const data = bytes.subarray(1);
      try {
        switch (bytes[0]) {
          case Wire.vector: {
            const update = Y.encodeStateAsUpdate(this.doc,data);
            if (update.length > 2) this.net.links.get(id)?.send(packet(Wire.update,update));
            this.presence();
            break;
          }
          case Wire.update:
            Y.applyUpdate(this.doc,data,remote);
            break;
          case Wire.presence: {
            if (data.length > 32000) return;
            const p = JSON.parse(dec.decode(data)) as Presence;
            if (typeof p.name !== 'string' || typeof p.path !== 'string' || !Array.isArray(p.ranges)) return;
            p.name = p.name.trim().slice(0,28) || 'Guest';
            p.path = p.path.slice(0,1024);
            p.ranges = p.ranges.slice(0,16);
            const last = this.peers.get(id);
            this.peers.set(id,p);
            if (last?.name !== p.name || last.path !== p.path || last.away !== p.away) this.render();
            this.paint();
          }
        }
      } catch { host.notify('Could not sync a collaborator update.'); }
    }
    // Files retain their CRDT and undo history across renames.
    sync(rename?: [string,string]) {
      if (this.receiving || (!this.ready && !this.owner)) return;
      const project = host.snapshot();
      this.doc.transact(() => {
        if (rename) {
          const [old, path] = rename, id = this.ids.get(old);
          if (id) { this.ids.delete(old); this.ids.set(path,id); }
        }
        for (const path of this.ids.keys()) if (!project.files.has(path)) this.ids.delete(path);
        for (const [path, value] of project.files) {
          if (path === board) continue;
          let id = this.ids.get(path);
          if (!id) {
            id = random(12);
            this.ids.set(path,id);
            if (value) this.doc.getText(id).insert(0,value);
          } else change(this.doc.getText(id), value);
          this.track(id);
        }
        // Applying a board is one validated operation, including any new TS modules.
        const raw = project.files.get(board);
        if (raw !== this.meta.get('board')) {
          if (raw === undefined) this.meta.delete('board');
          else this.meta.set('board',raw);
        }
        if (project.entry !== this.meta.get('entry')) this.meta.set('entry',project.entry);
      }, this.ready ? typing : null);
      this.previous = new Map(this.ids);
      this.presence();
    }
    track(id: string) {
      if (!this.undoers.has(id)) this.undoers.set(id, new Y.UndoManager(this.doc.getText(id), {
        trackedOrigins: new Set([typing]), captureTimeout: 500,
      }));
    }
    edit(path: string, e: M.editor.IModelContentChangedEvent, model: M.editor.ITextModel) {
      if (!this.ready || this.receiving) return;
      const id = this.ids.get(path);
      if (!id) return;
      const text = this.doc.getText(id);
      const bom = text.toString().startsWith('\uFEFF') ? 1 : 0;
      this.doc.transact(() => {
        if (e.isFlush || e.isEolChange) return change(text,model.getValue(0,true));
        for (const c of [...e.changes].sort((a,b) => b.rangeOffset-a.rangeOffset)) {
          if (c.rangeLength) text.delete(c.rangeOffset + bom,c.rangeLength);
          if (c.text) text.insert(c.rangeOffset + bom,c.text);
        }
      },typing);
    }
    pull() {
      if (!this.meta.has('entry')) return;
      const files = new Map<string,string>(), renames = new Map<string,string>();
      const ids = new Map([...this.ids].map(([path,id])=>[id,path]));
      if (this.ids.size > 1024) throw Error('Too many shared files');
      let size = 0;
      for (const [path,id] of this.ids) {
        if (!host.allowed(path) || typeof id !== 'string' || !/^[0-9a-f]{24}$/.test(id)) throw Error('Invalid path');
        const text = this.doc.getText(id).toString();
        if ((size += text.length) > 16000000) throw Error('Workspace too large');
        files.set(path,text);
        this.track(id);
      }
      const raw = this.meta.get('board');
      if (typeof raw === 'string') files.set(board,raw);
      for (const [path,id] of this.previous) {
        const next = ids.get(id);
        if (next && path !== next) renames.set(path,next);
      }
      this.previous = new Map(this.ids);
      this.receiving = true;
      try {
        const initial = !this.ready;
        host.receive({files,entry:this.meta.get('entry')!},initial,renames);
        this.ready = true;
        if (initial && dialog().open) dialog().close();
        if (initial) this.render();
        this.paint();
        this.presence();
      } finally { this.receiving = false; }
    }
    presence() {
      if (!this.ready || this.pending || this.ended) return;
      this.pending = window.setTimeout(() => {
        this.pending = 0;
        const path = host.selected(), id = this.ids.get(path);
        const model = host.editor.getModel();
        const ranges = [];
        if (model && id) {
          const text = this.doc.getText(id);
          const bom = text.toString().startsWith('\uFEFF') ? 1 : 0;
          const at = (p: M.IPosition) => Y.createRelativePositionFromTypeIndex(text,model.getOffsetAt(p)+bom);
          for (const s of (host.editor.getSelections() ?? []).slice(0,16))
            ranges.push({ anchor:at(s.getSelectionStart()), head:at(s.getPosition()) });
        }
        this.broadcast(packet(Wire.presence, enc.encode(JSON.stringify({
          name:name.value.trim().slice(0,28), path, ranges, away:document.hidden,
        }))));
        this.paint();
      },50);
    }
    color(id: string) {
      return palette[[this.net.id,...this.net.links.keys()].sort().indexOf(id) % palette.length] ?? palette[0];
    }
    offset(p: Position, path: string) {
      try {
        const abs = Y.createAbsolutePositionFromRelativePosition(Y.createRelativePositionFromJSON(p),this.doc);
        const id = this.ids.get(path);
        if (abs && id && abs.type === this.doc.getText(id))
          return Math.max(0,abs.index - (abs.type.toString().startsWith('\uFEFF') ? 1 : 0));
      } catch {}
      return 0;
    }
    paint() {
      const editor = host.editor, model = editor.getModel();
      const marks: M.editor.IModelDeltaDecoration[] = [];
      for (const tag of this.tags) editor.removeContentWidget(tag);
      this.tags = [];
      if (model) for (const [id,p] of this.peers) {
        if (!p.path || p.path !== host.selected() || p.path === board || p.away) continue;
        const color = this.color(id);
        for (const [i,sel] of p.ranges.entries()) {
          if (!sel?.head || !sel.anchor) continue;
          const a = this.offset(sel.anchor,p.path), h = this.offset(sel.head,p.path);
          const start = model.getPositionAt(Math.min(a,h)), end = model.getPositionAt(Math.max(a,h));
          if (a !== h) marks.push({
            range: { startLineNumber:start.lineNumber, startColumn:start.column, endLineNumber:end.lineNumber, endColumn:end.column },
            options: { className:'peer-selection-' + palette.indexOf(color) },
          });
          const node = document.createElement('div');
          node.className = 'peer-caret';
          node.style.color = color;
          node.style.height = host.lineHeight() + 'px';
          if (!i) {
            const flag = document.createElement('span');
            flag.textContent = p.name;
            flag.style.backgroundColor = color;
            node.append(flag);
          }
          const position = model.getPositionAt(h);
          if (position.lineNumber === 1) node.classList.add('peer-first');
          const tag = { getId: () => 'peer.' + id + '.' + i, getDomNode: () => node,
            getPosition: () => ({ position, preference: [0] }) };
          this.tags.push(tag);
          editor.addContentWidget(tag);
        }
      }
      this.cursors.set(marks);
    }
    render() {
      const count = this.peers.size + 1;
      label.textContent = this.ended ? 'Ended' : this.online && this.ready ? String(count) : '…';
      $('share').classList.toggle('live', !this.ended);
      $('share').title = this.ended ? 'Session ended' : 'Shared workspace · ' + count + ' online';
      $('room-status').textContent = this.ended ? (this.ready ? 'Sharing ended. You can still fork this copy.' : 'This link is no longer active.')
        : this.status || (!this.ready ? 'Receiving workspace…' : !this.peers.size ? 'Waiting for someone to join' : count + ' online');
      $('peer-list').replaceChildren();
      badges.replaceChildren();
      for (const [id,p] of this.peers) {
        const row = document.createElement('button');
        if (badges.childElementCount < 3) {
          const badge = document.createElement('i');
          badge.textContent = Array.from(p.name)[0].toUpperCase();
          badge.style.backgroundColor = this.color(id);
          badge.title = p.name;
          badge.style.opacity = p.away ? '0.5' : '1';
          badges.append(badge);
        }
        row.className = 'peer-row';
        row.style.borderLeftColor = this.color(id);
        const who = document.createElement('strong'), where = document.createElement('small');
        who.textContent = p.name + (p.away ? ' · away' : '');
        where.textContent = (p.path.slice(1) || 'Workspace') + ' · ' + this.net.links.get(id)?.transport;
        row.append(who,where);
        row.disabled = !p.path;
        row.onclick = () => {
          dialog().close();
          host.jump(p.path,p.ranges[0] ? this.offset(p.ranges[0].head,p.path) : 0);
        };
        $('peer-list').append(row);
      }
      $('room-link').hidden = !this.online || !this.ready || this.ended;
      $('room-stop').textContent = this.owner ? 'Stop sharing' : this.ready ? 'Leave workspace' : 'Back to my workspace';
      $('room-export').hidden = !this.ready;
      $('room-fork').hidden = this.owner || !this.ready;
      $('room-detail').textContent = this.owner ? 'Anyone with the link can edit. Keep a tab connected. Stop sharing revokes this link.'
        : 'Your browser files are untouched. Fork to keep an independent copy in this browser.';
    }
    dispose() {
      this.net.close(this.owner);
      this.ended = true;
      clearInterval(this.interval);
      clearTimeout(this.pending);
      this.peers.clear();
      this.paint();
      this.cursors.clear();
      this.doc.destroy();
    }
  }
  function begin(secret: string, owner: boolean) {
    host.lock(true);
    session = new Session(owner,secret);
    $('room-intro').hidden = true;
    $('room-active').hidden = false;
    session.render();
  }
  $('share').onclick = () => {
    if (!dialog().open) dialog().showModal();
    session?.render();
  };
  $('room-start').onclick = () => {
    if (session) return;
    remember();
    try { begin(random(32),true); }
    catch (e) { host.lock(false); dialog().close(); host.notify(String(e)); }
  };
  $('room-copy').onclick = async () => {
    try {
      await navigator.clipboard.writeText(field('invite-link').value);
      $('room-copy').textContent = 'Copied';
      setTimeout(() => $('room-copy').textContent='Copy link',1600);
    } catch {
      field('invite-link').select();
      $('room-status').textContent = 'Select and copy the link above.';
    }
  };
  $('room-export').onclick = () => button('download-zip').click();
  const forkDialog = $('fork-dialog') as HTMLDialogElement;
  const forkName = field('fork-name');
  const forkError = $('fork-error');
  function forkFailure(error: unknown) {
    forkError.textContent = error instanceof DOMException
      ? 'Could not save in this browser. Check storage space and permissions, or go back and download a ZIP.'
      : error instanceof Error ? error.message : String(error);
  }
  $('room-fork').onclick = () => {
    if (!session?.ready || session.owner) return;
    forkError.textContent = '';
    forkName.value = '';
    try { forkName.value = host.forkName(); }
    catch (e) { forkFailure(e); }
    forkDialog.showModal();
    forkName.select();
  };
  $('fork-cancel').onclick = () => forkDialog.close();
  $('fork-form').onsubmit = event => {
    event.preventDefault();
    if (!session?.ready || session.owner) return;
    try {
      host.fork(forkName.value);
    } catch (e) {
      forkFailure(e);
      return;
    }
    // Leave only after the full snapshot has been committed. Never end the host's room.
    session.dispose();
    session = undefined;
    location.reload();
  };
  $('room-stop').onclick = () => {
    if (!session) return;
    const owner = session.owner;
    if (!owner && session.ready && !confirm('Leave this workspace? Fork it or download a ZIP first to keep a copy.')) return;
    session.dispose();
    session = undefined;
    host.lock(false);
    if (!owner) {
      history.replaceState(null,'',location.pathname); location.reload();
      return;
    }
    $('room-intro').hidden = false;
    $('room-active').hidden = true;
    field('invite-link').value = '';
    badges.replaceChildren();
    label.textContent = 'Share';
    $('share').classList.remove('live');
    $('share').title = 'Share workspace';
    dialog().close();
  };
  const changed = () => session?.presence();
  host.editor.onDidChangeCursorSelection(changed);
  host.editor.onDidChangeModel(changed);
  document.addEventListener('visibilitychange',changed);
  window.addEventListener('pagehide',e => { if (!e.persisted) session?.net.close(); });
  if (invite) {
    begin(invite,false);
    dialog().showModal();
  }
  return {
    sync: (rename?: [string,string]) => session?.sync(rename),
    edit: (path: string,e: M.editor.IModelContentChangedEvent,model: M.editor.ITextModel) => session?.edit(path,e,model),
    changed,
    undo(redo: boolean) {
      const id = session?.ids.get(host.selected());
      const manager = id && session?.undoers.get(id);
      if (!manager) return false;
      if (redo) manager.redo(); else manager.undo();
      return true;
    },
  };
}
