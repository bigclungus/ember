import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Libraries, libraryName, commitUrl } from './github.js';
import { compile } from './compiler.js';

const repo = 'https://github.com/example/ember.git';
const key = repo+'#/std/string';
const commit='a'.repeat(40), tree='b'.repeat(40), sha='c'.repeat(40);
const text = '// unicode λ\nfn x() {}', bytes = Buffer.from(text);
const entry = {mode:'100644',type:'blob',size:bytes.length,sha,path:'std/string/index.ember'};
const main = '@!repo(pkg, https://github.com/Example/Ember/)\n@!repo(pkg, '+repo+')\n@!include(pkg/std/string)\n@!include(pkg/std/string/index.ember)\nfn main(){x();}';

test('repository aliases and package spellings resolve once, with no implicit reads of local files',()=>{
  assert.equal(compile(main,new Map([['/std/string',text]])).missing,key);
  const result = compile(main,new Map([[key,text]]));
  assert.ok(result.program,result.error?.message);
  assert.deepEqual([...result.included],[key]);
  assert.equal(compile(main.replaceAll(/@!include.*\n/g,'')).missing,undefined);
});

test('direct public GitHub requests pin revisions, deduplicate and fetch only included blobs',async t=>{
  const calls:string[]=[];
  let head=commit;
  t.mock.method(globalThis,'fetch',async (url:string,options:RequestInit)=>{
    calls.push(url);
    assert.ok(url.startsWith('https://api.github.com/repos/example/ember/'));
    assert.equal(options.credentials,'omit');
    assert.equal(options.referrerPolicy,'no-referrer');
    assert.equal(options.redirect,'error');
    assert.equal(options.body,undefined);
    if (url.endsWith('/commits/master')) {
      assert.equal(options.cache,'no-store');
      return Response.json({sha:head,commit:{tree:{sha:tree}}});
    }
    if (url.endsWith('/git/trees/'+tree+'?recursive=1')) return Response.json({
      sha:tree,tree:[entry,{...entry,path:'unused.ember',sha:'d'.repeat(40)}]
    });
    assert.ok(url.endsWith('/git/blobs/'+sha));
    return Response.json({sha,encoding:'base64',content:bytes.toString('base64')});
  });
  const libs=new Libraries();
  await Promise.all([libs.load(key),libs.load(key)]);
  await libs.load(key);
  assert.equal(calls.length,3);
  assert.equal(libs.files.get(key),text);
  head="d".repeat(40);
  const reload=new Libraries();
  await reload.load(key);
  assert.equal(calls.length,6);
  assert.equal(libs.pins.get(repo)!.commit,commit);
  assert.equal(reload.pins.get(repo)!.commit,head);
  assert.ok(compile(main,reload.files).program);
});

test('malformed hosts, ambiguous paths, symlinks, truncated trees and API errors fail closed',async t=>{
  let calls=0;
  let response:Response;
  t.mock.method(globalThis,'fetch',async ()=>{calls++;return response;});
  const libs=()=>new Libraries(new Map([[repo,{commit,tree}]]));
  await assert.rejects(libs().load('https://github.com.fake.example/u/p.git#/x'),/Only public GitHub/);
  assert.equal(calls,0);
  for (const [body,reason] of [
    [{tree:[],truncated:true},/incomplete tree/],
    [{tree:[entry,{...entry,path:'std/string.ember'}]},/Ambiguous/],
    [{tree:[{...entry,mode:'120000'}]},/regular file/],
    [{tree:[{...entry,size:1000001}]},/size limit/],
    [{tree:[]},/Missing in/],
  ] as const) {
    response=Response.json({sha:tree,...body});
    await assert.rejects(libs().load(key),reason);
  }
  const retry=libs();
  for (const [status,reason] of [[403,/rate-limited/],[404,/public access/]] as const) {
    response=new Response('',{status});
    await assert.rejects(retry.load(key),reason);
  }
  assert.equal(retry.files.size,0);
});

test('module imports read a pinned library root and its child across both extensions',async t=>{
  const src='@!repo(pkg, '+repo+')\nuse pkg::mem::answer; fn main(){ let x=answer(); }';
  const files=['mod mem;','fn answer():Uint{42}'];
  const paths=['lib.ember','mem/mod.mbr'];
  const treeFiles=files.map((s,i)=>({...entry,path:paths[i],size:Buffer.byteLength(s),sha:String(i).repeat(40)}));
  const calls:string[]=[];
  t.mock.method(globalThis,'fetch',async (url:string)=>{
    calls.push(url);
    if(url.endsWith('?recursive=1')) return Response.json({sha:tree,tree:treeFiles});
    const i=treeFiles.findIndex(e=>url.endsWith(e.sha));
    assert.ok(i>=0,url);
    return Response.json({sha:treeFiles[i].sha,encoding:'base64',content:Buffer.from(files[i]).toString('base64')});
  });
  const libs=new Libraries(new Map([[repo,{commit,tree}]]));
  libs.files.set('/mem.mbr','io local:Lamp;');
  for(const path of ['/lib.mbr','/mem.mbr']) {
    const result=compile(src,libs.files);
    assert.equal(result.missing,repo+'#'+path);
    await libs.load(result.missing!);
  }
  const result=compile(src,libs.files);
  assert.ok(result.program,result.error?.message);
  assert.ok(result.analysis!.functions.has('pkg::mem::answer'));
  assert.equal(calls.length,3);
});

test('repository selectors scope aliases, includes, origins and modules by revision',()=>{
  const declare=(rev:string)=>'!@repo(pkg, '+repo+rev+') // library\n';
  const body='@!include(pkg/std/string)\nfn main(){ x(); }';
  assert.equal(compile(declare('')+declare(', master')+body).missing,key);
  assert.match(compile(declare(', v1')+declare(', v2')+body).error!.message,/alias pkg already/);
  for(const rev of [', ', ', v1, v2',', ../foo',', .',', topic//foo']) {
    assert.match(compile(declare(rev)+body).error!.message,/revision/,rev);
  }
  assert.match(compile('fn main(){\n'+declare(', HEAD')+'}').error!.message,/top level/);
  const prefix=repo+'@Feature/API#';
  const files=new Map([[prefix+'/std/string','@!include(/base)\nfn x(){ y(); }'],[prefix+'/base','fn y(){}']]);
  const start=declare(', Feature/API')+'@!repo(same, '+repo+', Feature/API)\n@!include(same/base)\n';
  const b=compile(start+body,files);
  assert.ok(b.program,b.error?.message);
  assert.deepEqual([...b.included],[prefix+'/base',prefix+'/std/string']);
  const main='!@repo(a, '+repo+', Feature/API)\n@!repo(b, '+repo+', v2)\nfn main(){a::mem::x();b::mem::x();}';
  for(const url of [prefix,repo+'@v2#']) {
    files.set(url+'/lib.mbr','mod mem;');
    files.set(url+'/mem.mbr','fn x(){}');
  }
  const both=compile(main,files);
  assert.ok(both.program,both.error?.message);
  assert.equal(both.included.size,4);
  files.set(prefix+'/mem.mbr','fn x(){oops();}');
  assert.equal(compile(main,files).error?.at.file,prefix+'/mem.mbr');
});

test('GitHub resolves each selector once per session and preserves case and URL boundaries', async t=>{
  const refs=['Feature/API','v1.2.3','tags/v2','HEAD','master~1','hotfix/#42+more','a'.repeat(8),commit];
  const urls:string[]=[];
  t.mock.method(globalThis,'fetch',async (url:string,opts:RequestInit)=>{
    if(url.includes('/commits/')) {
      urls.push(url);
      assert.equal(opts.cache,url.endsWith('/'+commit)?'force-cache':'no-store');
      return Response.json({sha:commit,commit:{tree:{sha:tree}}});
    }
    if(url.endsWith('?recursive=1')) return Response.json({sha:tree,tree:[entry]});
    return Response.json({sha,encoding:'base64',content:bytes.toString('base64')});
  });
  const libs=new Libraries();
  for(const ref of refs) {
    const src='!@repo(a, '+repo+', '+ref+')\n@!include(a/std/string)\nfn main(){x();}';
    const missing=compile(src,libs.files).missing!;
    assert.equal(libraryName(missing),'example/ember@'+ref+'/std/string');
    await libs.load(missing);
    assert.ok(compile(src,libs.files).program);
  }
  assert.equal(libs.pins.size,refs.length);
  assert.deepEqual(urls,refs.map(ref=>'https://api.github.com/repos/example/ember/commits/'+encodeURIComponent(ref)));
});

test('a missing revision never falls back to another tree and can be retried',async t=>{
  const libs=new Libraries();
  let calls=0;
  t.mock.method(globalThis,'fetch',async (url:string)=>{
    calls++;
    assert.ok(url.endsWith('/commits/missing')||url.endsWith('/commits/master'));
    return new Response('',{status:calls===1?422:404});
  });
  for(const ref of ['missing','missing','master']) {
    const path=ref==='master'?key:repo+'@missing#/std/string';
    await assert.rejects(libs.load(path),ref==='master'?/master.*HEAD/:/example\/ember@missing/);
  }
  assert.equal(calls,3);
  assert.equal(libs.pins.size,0);
  assert.equal(libs.files.size,0);
});

test('a fresh branch with compiler errors remains inspectable at the new commit',async t=>{
  const src='!@repo(pkg, '+repo+')\nuse pkg::answer; fn main(){answer();}';
  let head=commit;
  t.mock.method(globalThis,'fetch',async (url:string)=>{
    const code=head===commit?'fn answer(){}':'fn answer(){missing();}';
    if(url.endsWith('/commits/master')) return Response.json({sha:head,commit:{tree:{sha:head}}});
    if(url.includes('git/trees/')) return Response.json({
      sha:head,tree:[{...entry,sha:head,path:'lib.mbr',size:code.length}]
    });
    return Response.json({sha:head,encoding:'base64',content:Buffer.from(code).toString('base64')});
  });
  const key=repo+'#/lib.mbr';
  const first=new Libraries();
  await first.load(key);
  assert.ok(compile(src,first.files).program);
  head='d'.repeat(40);
  const refreshed=new Libraries();
  await refreshed.load(key);
  const result=compile(src,refreshed.files);
  assert.match(result.error!.message,/Unknown function/);
  assert.equal(result.error!.at.file,key);
  assert.ok(result.included.has(key));
  assert.match(refreshed.files.get(key)!,/missing/);
  assert.equal(commitUrl(repo,refreshed.pins.get(repo)!.commit),'https://github.com/example/ember/commit/'+head);
});

test('repo aliases work in nested files, direct paths, re-exports and the value inspector', () => {
  const head = '!@repo(std, ' + repo + ')\n';
  const src = head + 'mod keyboard; fn main(){ keyboard::run(); }';
  const files = new Map([
    ['/app/keyboard.mbr', 'use std::collections::{Vector, new}; export std::collections::Vector; fn run():Vector = new();'],
    [repo+'#/lib.mbr', 'mod collections {struct Vector; fn new():Vector = Vector;}'],
  ]);
  const result = compile(src,files,undefined,'/app/main.mbr');
  assert.ifError(result.error);
  assert.ok(result.definitions['keyboard::Vector']);
  assert.ok(result.included.has(repo+'#/lib.mbr'));
  assert.ifError(compile(head+'mod nested { fn f()=std::collections::new(); }',files,undefined,'/app/lib.mbr').error);
  assert.ifError(compile(head+'fn main(){}',files,'std::collections::new()').error);
});

test('absolute paths, qualified tails and shadowed repo aliases do not fetch dependencies', () => {
  const head = '!@repo(std, ' + repo + ')\n';
  for (const body of [
    'mod std {fn local(){}} fn main(){std::local();}',
    'mod data {fn local(){}} use data as std; fn main(){std::local();}',
    'mod other {mod std {fn local(){}}} fn main(){other::std::local();}',
    'mod other {mod std {fn local(){}}} use other::*; fn main(){std::local();}',
  ]) {
    const b = compile(head + body);
    assert.equal(b.missing,undefined);
    assert.ifError(b.error);
  }
  const files = new Map([[repo+'#/lib.mbr','fn value() = 42;']]);
  for (const path of ['::std::value','self::std::value','super::std::value']) {
    const b = compile(head+'mod m {use '+path+';} fn main(){std::value();}',files);
    assert.match(b.error?.reason ?? '', /Unresolved import/);
  }
  const abs = compile(head+'fn main(){ ::std::value(); }');
  assert.equal(abs.missing,undefined);
  assert.match(abs.error?.reason ?? '', /Unknown item std.*Remove the leading ::/);
  const rooted = compile(head+'mod keyboard { use ::std::value; } fn main(){}');
  assert.equal(rooted.missing,undefined);
  assert.match(rooted.error?.reason ?? '', /Unresolved import ::std::value.*Remove the leading ::/);
  const glob = compile(head+'mod m {use ::*; export std::value;} fn main(){std::value();}',files);
  assert.ifError(glob.error);
  assert.match(compile(head+'fn main(){std::value();}',new Map([[repo+'#/lib.mbr','fn value() = std::value();']])).error?.reason ?? '', /Unknown module or type std/);
});
