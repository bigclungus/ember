import { test } from 'node:test';
import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

// Exercise the actual page handlers against a minimal DOM and the real WASM.
type PageEvent = Pick<Event, 'type' | 'preventDefault'> & { key?: string };
const tags: Record<string, string> = {
  'line-numbers': 'input', 'instruction-numbers': 'input',
  program: 'textarea', address: 'input', 'program-slot': 'select',
  'save-slot': 'button', 'load-slot': 'button', load: 'button', step: 'button', run: 'button', stop: 'button',
};

class Element {
  value = '';
  getBoundingClientRect() { return { top: 0 }; }
  scrollTop = 0;
  clientWidth = 540;
  className = '';
  textContent = '';
  attributes: Record<string, string> = {};
  listeners: Record<string, ((event: PageEvent) => void)[]> = {};
  children: Element[] = [];
  style = { setProperty() {} };
  classList = { toggle() {} };
  hidden = false;
  focused = false;
  checked = false;
  disabled = false;
  constructor(readonly id = '', readonly localName = tags[id] ?? 'div') {}
  addEventListener(type: string, fn: (event: PageEvent) => void) { (this.listeners[type] ??= []).push(fn); }
  dispatchEvent(event: PageEvent) { for (const fn of this.listeners[event.type] ?? []) fn(event); return true; }
  click() { this.dispatchEvent(new Event('click')); }
  setAttribute(name: string, value: string) { this.attributes[name] = String(value); }
  getAttribute(name: string) { return this.attributes[name]; }
  append(...items: Element[]) { this.children.push(...items); }
  replaceChildren(...items: Element[]) { this.children = items; }
  focus() { this.focused = true; }
  blur() { this.focused = false; }
}

const values = new Map<string, string>();
const localStorage: Pick<Storage, 'getItem' | 'setItem'> = {
  getItem: key => values.get(key) ?? null,
  setItem: (key, value) => values.set(key, String(value)),
};
let serial = 0;
async function page(entry = `./app.js?instance=${serial++}`) {
  const elements = new Map<string, Element>();
  const get = (id: string) => {
    const element = elements.get(id) ?? new Element(id);
    elements.set(id, element);
    return element;
  };
  get('program').value = 'NOP'; get('program-slot').value = '1'; get('address').value = '0';
  get('memory-format').value = get('stack-format').value = 'DEC';
  get('stack-follow').checked = true;
  const group = (names: string[]) => names.map((name, i) => {
    const tab = get('tab-' + name); tab.setAttribute('aria-controls', 'panel-' + name); tab.setAttribute('aria-selected', String(i === 0)); get('panel-' + name).hidden = i !== 0; return tab;
  });
  const tabs = group(['instructions', 'directives', 'terms']);
  const panes = group(['reference', 'debugger']);
  const viewers = group(['memory', 'stack']);
  Object.assign(globalThis, {
    document: {
      getElementById: (id: string) => id === 'source' ? null : get(id), querySelector: () => get('editor-shell'),
      querySelectorAll: (selector: string) => selector.startsWith('.pane-') ? panes : selector.startsWith('.viewer-') ? viewers : tabs, createElement: (tag: string) => new Element('', tag),
    },
    window: { localStorage, innerHeight: 800 },
    confirm: () => true,
    fetch: async (url: URL) => new Response(await readFile(url)),
  });
  await import(entry);
  assert.match(get('status').textContent, /^Loaded /);
  return { get, tabs };
}

test('the deployed debugger and assembler load from the same release', async () => {
  const dist = new URL('../../dist/', import.meta.url);
  const html = await readFile(new URL('index.html', dist), 'utf8');
  const entry = html.match(/src="(app\.js\?v=[a-f0-9]+)"/)?.[1];
  assert.ok(entry);
  const url = new URL(entry, dist);
  const imports: URL[] = [];
  const hooks = registerHooks({
    resolve(specifier, context, next) {
      const result = next(specifier, context);
      if (result.url.startsWith(dist.href)) imports.push(new URL(result.url));
      return result;
    },
  });
  try {
    await page(url.href);
  } finally {
    hooks.deregister();
  }
  assert.ok(imports.some(item => item.pathname.endsWith('/assembler.js')));
  for (const item of imports) assert.equal(item.search, url.search, item.pathname);
});

test('working draft and four slots persist through a page reload, with accessible reference tabs', async () => {
  values.clear();
  let { get, tabs } = await page();
  for (let i = 1; i <= 4; i++) {
    get('program-slot').value = String(i);
    get('program').value = `MOV A, ${i}`;
    get('program').dispatchEvent(new Event('input'));
    get('save-slot').click();
    assert.equal(get('storage-status').textContent, `Saved to slot ${i}.`);
  }
  ({ get, tabs } = await page());
  assert.equal(get('program').value, 'MOV A, 4');
  for (let i = 1; i <= 4; i++) {
    get('program-slot').value = String(i); get('load-slot').click();
    assert.equal(get('program').value, `MOV A, ${i}`);
  }
  tabs[1].click();
  assert.equal(tabs[1].getAttribute('aria-selected'), 'true');
  assert.equal(get('panel-directives').hidden, false);
  assert.equal(get('panel-instructions').hidden, true);
  tabs[1].dispatchEvent({ type: 'keydown', key: 'ArrowRight', preventDefault() {} });
  assert.equal(tabs[2].getAttribute('aria-selected'), 'true');
  assert.equal(get('panel-terms').hidden, false);
  assert.equal(get('panel-directives').hidden, true);
  assert.equal(tabs[2].focused, true);
});

test('HALT is shown in the inspector and stops Step and Run until reset', async () => {
  values.clear();
  const { get } = await page();
  get('program').value = 'MOV A, 1\nHALT\nMOV A, 99';
  get('program').dispatchEvent(new Event('input'));
  get('load').click();
  get('address').value = '4';
  get('tab-debugger').click();
  get('memory-jump').dispatchEvent(new Event('submit'));
  assert.equal(get('selected-address').textContent, '4');
  assert.equal(get('selected-dec').textContent, '31');
  assert.equal(get('selected-asm').textContent, 'HALT');
  get('step').click();
  get('step').click();
  assert.equal(get('status').textContent, 'Program halted. Load / reset to run again.');
  assert.equal(get('a').textContent, '1');
  assert.equal(get('pc').textContent, '4');
  assert.equal(get('step').disabled, true);
  assert.equal(get('run').disabled, true);
  get('load').click();
  assert.equal(get('step').disabled, false);
  get('run').click();
  await new Promise(resolve => setTimeout(resolve, 30));
  assert.equal(get('status').textContent, 'Program halted. Load / reset to run again.');
  assert.equal(get('a').textContent, '1');
  assert.equal(get('run').disabled, true);
});

test('device controls update from the running WASM session', async () => {
  values.clear();
  const { get } = await page();
  get('program').value = `@io:switch toggle, 100
@io:lamp light, 101
@io:textin keys, 102
@io:textout screen, 103, 2
MOV A, toggle
MOV B, byte [A]
MOV C, light
MOV byte [C], B
MOV A, keys
MOV B, byte [A]
MOV C, screen
MOV byte [C], B`;
  get('program').dispatchEvent(new Event('input'));
  get('load').click();
  const [toggle, light, keys, screen] = get('devices').children;
  const checkbox = toggle.children[1].children[0];
  checkbox.checked = true;
  checkbox.dispatchEvent(new Event('change'));
  const pad = keys.children[1].children[0];
  pad.focus();
  for (const key of ['X','Enter','Z','Escape']) pad.dispatchEvent(Object.assign(new Event('keydown'), {key}));
  assert.equal(pad.focused,false);
  assert.equal(keys.children[2].textContent, 'One character waiting');
  for (let i = 0; i < 8; i++) get('step').click();
  assert.equal(light.children[1].getAttribute('aria-label'), 'light: on');
  assert.equal(keys.children[2].textContent, 'Ready');
  assert.equal(screen.children[1].textContent, 'Z ');
  assert.equal(get('status').textContent, 'Program finished.');
});

test('stepping each expanded word keeps the correct gutter row and inspector', async () => {
  values.clear();
  const { get } = await page();
  get('program').value = 'mov f, 123\n@asm:push d, e, f\nmov e, [sp + 4]\n@asm:pop f, e, d';
  get('program').dispatchEvent(new Event('input'));
  get('load').click();
  get('instruction-numbers').checked = true;
  get('instruction-numbers').dispatchEvent(new Event('change'));
  get('tab-debugger').click();
  get('address').value = '16';
  get('memory-jump').dispatchEvent(new Event('submit'));
  for (let i = 1; i <= 3; i++) {
    get('step').click();
    const row = get('gutter').children[1];
    assert.equal(row.textContent, '4–12');
    assert.equal(row.className, 'active');
    assert.equal(get('pc').textContent, String(i*4));
    assert.equal(get('f').textContent, '123');
    assert.match(get('selected-asm').textContent, /MOV E, \[SP \+ 4\]/);
  }
  get('step').click();
  assert.equal(get('gutter').children[2].className, 'active');
});

test('gutter switches between source lines and addresses without resetting the CPU', async () => {
  values.clear();
  let { get } = await page();
  const labels = () => get('gutter').children.map(row => row.textContent);
  get('program').value = '; header\n\nstart:\nmov a, 7\nhalt\n#100\n@asm:data "hey"\n';
  get('program').dispatchEvent(new Event('input'));
  get('load').click();
  get('step').click();
  assert.deepEqual(labels(), ['1','2','3','4','5','6','7','8']);
  const message = get('status').textContent;
  get('instruction-numbers').checked = true;
  get('instruction-numbers').dispatchEvent(new Event('change'));
  assert.deepEqual(labels(), ['','','','0','4','','100–108','']);
  assert.equal(get('gutter').children[4].className, 'active');
  assert.equal(get('status').textContent, message);
  assert.equal(get('pc').textContent, '4');
  assert.equal(get('a').textContent, '7');
  get('step').click();
  assert.match(get('status').textContent, /halted/);
  ({ get } = await page());
  assert.equal(get('instruction-numbers').checked, true);
  assert.equal(labels()[3], '0');
  get('instruction-numbers').checked = false;
  get('line-numbers').checked = true;
  get('line-numbers').dispatchEvent(new Event('change'));
  assert.equal(labels()[3], '4');
  assert.equal(get('gutter').children[3].className, 'active');
  get('program').value = 'nop\n; comment\ninvalid';
  get('program').dispatchEvent(new Event('input'));
  get('load').click();
  assert.match(get('asm-status').textContent, /Line 3/);
  assert.equal(get('pc').textContent, '0', 'invalid assembly preserves the running snapshot');
  assert.deepEqual(labels(), ['1','2','3']);
});

test('stack tab follows noStack and restoring the default on reload', async () => {
  values.clear();
  const { get } = await page();
  const load = (source:string) => {
    get('program').value = source;
    get('program').dispatchEvent(new Event('input'));
    get('load').click();
    get('tab-debugger').click();
    get('tab-stack').click();
  };
  load('@conf:noStack\nnop');
  assert.equal(get('sp').textContent, '0');
  assert.match(get('stack-status').textContent, /disabled by @conf:noStack/);
  assert.equal(get('stack-grid').hidden, true);
  load('nop');
  assert.equal(get('sp').textContent, '1048576');
  assert.match(get('stack-status').textContent, /Empty/);
  assert.equal(get('stack-grid').hidden, false);
});

test('memory navigation, formats, write flashes and stack tracking share a live session', async () => {
  values.clear();
  const { get } = await page();
  get('program').value = `@io:textin keys, 4000
mov a, 72
push a
mov [buf], a
mov b, byte [keys]
halt
#2048
buf: @asm:data 72, 10, 0`;
  get('program').dispatchEvent(new Event('input'));
  get('load').click();
  get('tab-debugger').click();
  const jump = (value: string) => {
    get('address').value = value;
    get('memory-jump').dispatchEvent(new Event('submit'));
  };
  jump('BuF');
  assert.equal(get('selected-address').textContent, '2048');
  assert.equal(get('selected-hex').textContent, '00000048');
  assert.equal(get('selected-ascii').textContent, 'H');
  get('memory-format').value = 'ASCII';
  get('memory-format').dispatchEvent(new Event('change'));
  function cells() {
    return get('memory-space').children.flatMap(row => row.children.slice(1));
  }
  const cell = (n: number) => cells().find(c => c.attributes['data-address'] === String(n))!;
  assert.equal(cell(2052).textContent, '\\n');
  assert.equal(cell(2056).textContent, '\\0');
  cell(2052).click();
  assert.equal(get('selected-dec').textContent, '10');
  jump('1048576');
  assert.match(get('memory-error').textContent, /1048575/);
  assert.equal(get('selected-address').textContent, '2052');
  get('step').click();
  get('step').click();
  get('tab-stack').click();
  assert.equal(get('panel-reference').hidden, true);
  assert.equal(get('panel-debugger').hidden, false);
  assert.equal(get('selected-address').textContent, '1048572');
  assert.equal(get('selected-dec').textContent, '72');
  assert.match(get('stack-status').textContent, /1 of 16384/);
  get('tab-memory').click();
  get('step').click();
  assert.match(cell(2048).className, /written/);
  jump('keys');
  assert.match(cell(4000).className, /io/);
  const pad = get('devices').children[0].children[1].children[0];
  pad.value = 'Y';
  pad.dispatchEvent(new Event('input'));
  assert.equal(get('selected-ascii').textContent, 'Y');
  get('step').click();
  assert.equal(get('b').textContent, '89');
  assert.equal(get('selected-dec').textContent, '0');
  get('memory-width').value = 'word';
  get('memory-width').dispatchEvent(new Event('change'));
  get('memory-follow').checked = true;
  get('memory-follow').dispatchEvent(new Event('change'));
  assert.equal(get('selected-asm').textContent, 'HALT');
});
