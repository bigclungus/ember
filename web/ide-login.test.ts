import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';

// Exercise the actual /connected script without sending a request to Pocket ID.
const source = readFileSync('deploy/server.mts', 'utf8');
const script = source.split("path === '/connected'")[1].split('<script>')[1].split('</script>')[0];
const challenge = '01234567'.repeat(8);
const code = 'a'.repeat(64);
function tab() {
  const data = new Map<string,string>();
  return (hash:string) => {
    const state = { next:'', broadcast:'', code:'', message:'', start:null as (()=>void)|null };
    const text = {
      set textContent(value:string) {state.message=value},
      after(button: { onclick:()=>void }) {state.start=button.onclick},
    };
    runInNewContext(script, {
      location:{hash:'#'+hash, replace:(url:string)=>{state.next=url}},
      history:{replaceState(){}},
      sessionStorage:{
        getItem:(k:string)=>data.get(k)??null,
        setItem:(k:string,v:string)=>data.set(k,v),
        removeItem:(k:string)=>data.delete(k),
      },
      document:{querySelector:()=>text,createElement:()=>({})},
      BroadcastChannel:class {
        constructor(name:string) {state.broadcast=name}
        postMessage(msg:string) {state.code=msg}
        close(){}
      },
      setTimeout(){},
    });
    return state;
  };
}

test('Pocket ID only hands a matching confirmed desktop sign-in back to loopback once', () => {
  const visit=tab();
  for (const invalid of ['0','65536','443','18080@invalid','-9000','evil']) {
    assert.equal(visit('desktop.'+challenge+'.'+invalid).start,null);
  }
  const initial=visit('desktop.'+challenge+'.42000');
  assert.match(initial.message,/01234567/);
  assert.equal(initial.next,'');
  assert.ok(initial.start);
  initial.start();
  assert.equal(initial.next,'https://dashboard.clung.us/ember-connect?challenge='+challenge);
  assert.equal(visit(code+'.'+code).next,'');
  assert.equal(visit(challenge+'.bad').next,'');
  const callback=visit(challenge+'.'+code);
  assert.equal(callback.next,'http://127.0.0.1:42000/finish/'+challenge+'#'+code);
  assert.equal(callback.broadcast,'');
  assert.equal(visit(challenge+'.'+code).next,'');
});

test('Pocket ID keeps normal browser sign-in inside the browser channel', () => {
  const callback=tab()(challenge+'.'+code);
  assert.equal(callback.broadcast,'ember-'+challenge);
  assert.equal(callback.code,code);
  assert.equal(callback.next,'');
});
