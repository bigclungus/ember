import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Libraries, readPins } from './github.js';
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
  t.mock.method(globalThis,'fetch',async (url:string,options:RequestInit)=>{
    calls.push(url);
    assert.ok(url.startsWith('https://api.github.com/repos/example/ember/'));
    assert.equal(options.credentials,'omit');
    assert.equal(options.referrerPolicy,'no-referrer');
    assert.equal(options.redirect,'error');
    assert.equal(options.body,undefined);
    if (url.endsWith('/commits?per_page=1')) return Response.json([{sha:commit,commit:{tree:{sha:tree}}}]);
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
  const reload=new Libraries(readPins(JSON.stringify([...libs.pins])));
  await reload.load(key);
  assert.equal(calls.length,5);
  assert.equal(reload.pins.get(repo)!.commit,commit);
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
  const files=['mod mem;','fn answer():uint{42}'];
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
  libs.files.set('/mem.mbr','io local:lamp;');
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
