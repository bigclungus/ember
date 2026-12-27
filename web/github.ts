// Browser-only transport. The Rust resolver chooses one canonical file key
// at a time. Never follow a repository-supplied download URL or send a draft.
type Pin = {commit:string; tree:string};
type BlobInfo = {mode:string; type:string; size:number; sha:string; path:string};
const sha = (s: unknown): s is string => typeof s === 'string' && /^[a-f0-9]{40}$/.test(s);
const github = /^https:\/\/github\.com\/([a-z0-9-]+\/[a-z0-9_-][a-z0-9_.-]*)\.git(?:@([^#\s]+))?$/;

// A library key is the normalized clone URL plus an optional selector.
// Rust escapes '%' and '#' so the file separator stays unambiguous.
function library(key:string) {
  const match = github.exec(key);
  if (!match) throw Error('Only public GitHub repositories are supported. Use https://github.com/owner/repo.git');
  const ref = decodeURIComponent(match[2] ?? 'master');
  if (ref.split('/').some(p=>!p || p==='.' || p==='..')) throw Error('Invalid repository revision');
  return {repo:match[1],ref};
}

export function libraryName(key:string) {
  const [url,...parts] = key.split('#');
  const path = parts.join('');
  if (!github.test(url)) return key;
  const {repo,ref} = library(url);
  return repo+'@'+ref+(path??'');
}

export function commitUrl(key:string, commit:string) {
  return 'https://github.com/'+library(key).repo+'/commit/'+commit;
}

async function request<T>(repo:string, path:string, ref?:string): Promise<T> {
  const endpoint = 'https://api.github.com/repos/' + repo + '/' + path;
  let r: Response;
  try {
    r = await fetch(endpoint,{credentials:'omit',referrerPolicy:'no-referrer',redirect:'error',
      cache:ref && !sha(ref) ? 'no-store' : 'force-cache', signal:AbortSignal.timeout(15000)});
  } catch {
    throw Error('Cannot reach GitHub for '+repo+'. Check your connection and the repository URL.');
  }
  if (r.status===403 || r.status===429) {
    const reset = Number(r.headers.get('x-ratelimit-reset'));
    const when = reset > Date.now()/1000 ? ' Retry after '+new Date(reset*1000).toLocaleTimeString()+'.' : ' Try again later.';
    throw Error('GitHub denied or rate-limited requests for '+repo+'.'+when);
  }
  if (ref && (r.status===404 || r.status===422)) {
    const hint=ref==='master' ? ' Try HEAD to use the default branch.' : '';
    throw Error('Cannot resolve '+repo+'@'+ref+'. Check the revision and public access.'+hint);
  }
  if (r.status===404) throw Error('GitHub could not find '+repo+' or its revision. Check the spelling and public access.');
  if (!r.ok) throw Error('GitHub returned HTTP '+r.status+' for '+repo+'.');
  return r.json();
}

async function resolveRef(repo:string, ref:string): Promise<Pin> {
  const head = await request<{sha:string;commit:{tree:{sha:string}}}>(repo,'commits/'+encodeURIComponent(ref),ref);
  if (!sha(head?.sha) || !sha(head.commit?.tree?.sha)) throw Error('Missing commit for '+repo+'@'+ref);
  if (sha(ref.toLowerCase()) && head.sha!==ref.toLowerCase()) throw Error('Commit mismatch for '+repo+'@'+ref);
  return {commit:head.sha, tree:head.commit.tree.sha};
}

async function index(repo:string, pin:Pin) {
  const data = await request<{tree:BlobInfo[];truncated:boolean;sha:string}>(repo,'git/trees/'+pin.tree+'?recursive=1');
  if (data.truncated) throw Error('GitHub returned an incomplete tree for '+repo+'. Use a smaller library repository.');
  if (data.sha!==pin.tree || !Array.isArray(data.tree)) throw Error('Invalid GitHub tree for '+repo);
  return new Map(data.tree.filter(item=>/\.(ember|mbr)$|(^|\/)ember\.toml$/.test(item.path)).map(item=>[item.path,item]));
}

async function source(repo:string, entry:BlobInfo) {
  if (entry.type!=='blob' || !['100644','100755'].includes(entry.mode) || !sha(entry.sha))
    throw Error(entry.path+' must be a regular file.');
  if (!Number.isSafeInteger(entry.size) || entry.size<0 || entry.size>1_000_000)
    throw Error(entry.path+' exceeds the library file size limit.');
  const blob = await request<{sha:string;encoding:string;content:string}>(repo,'git/blobs/'+entry.sha);
  if (blob.sha!==entry.sha || blob.encoding!=='base64') throw Error('Invalid GitHub blob for '+entry.path);
  const bytes = atob(blob.content);
  if (bytes.length!==entry.size) throw Error('Incomplete GitHub file '+entry.path);
  try {
    return new TextDecoder('utf-8',{fatal:true}).decode(Uint8Array.from(bytes,c=>c.charCodeAt(0)));
  } catch { throw Error(entry.path+' must contain UTF-8 text.'); }
}

export class Libraries {
  readonly files = new Map<string,string>();
  private readonly trees = new Map<string,Promise<Map<string,BlobInfo>>>();
  private readonly pending = new Map<string,Promise<void>>();
  constructor(readonly pins = new Map<string,Pin>(), readonly locked = new Map<string,string>()) {}

  load(key:string) {
    const existing = this.pending.get(key);
    if (existing) return existing;
    const task = this.resolve(key).finally(()=>this.pending.delete(key));
    this.pending.set(key,task);
    return task;
  }

  private async tree(url:string, repo:string, ref:string) {
    const pin = this.pins.get(url) ?? await resolveRef(repo,this.locked.get(url) ?? ref);
    const tree = await index(repo,pin);
    this.pins.set(url,pin);
    return tree;
  }

  private async resolve(key:string) {
    if (this.files.has(key)) return;
    const [url,...parts] = key.split('#');
    const path = parts.join('');
    const {repo,ref} = library(url);
    if (!this.trees.has(url)) {
      this.trees.set(url,this.tree(url,repo,ref).catch(error=>{ this.trees.delete(url); throw error; }));
    }
    const tree = await this.trees.get(url)!;
    const name = path.slice(1);
    const module = name.endsWith('.mbr');
    const stem = module ? name.slice(0,-4) : name;
    const root = parts.at(-1) === '/lib.mbr';
    const stems = root ? [stem] : [stem,stem+(module?'/mod':'/index')];
    const candidates = stems.flatMap(base=>[base+'.mbr',base+'.ember']);
    const found = candidates.map(p=>tree.get(p)).filter((v):v is BlobInfo=>!!v);
    if (found.length>1) throw Error('Ambiguous '+(module?'module':'package')+' in '+libraryName(url)+': '+found.map(v=>v.path).join(', '));
    const [item] = found;
    if (!item) throw Error('Missing in '+libraryName(url)+': expected '+candidates.join(' or ')+'.');
    if (root) {
      const manifest = tree.get(name.slice(0, -7) + 'ember.toml');
      if (manifest) this.files.set(key.slice(0, -7) + 'ember.toml', await source(repo, manifest));
    }
    this.files.set(key,await source(repo,item));
  }
}
