import { assemble, type LineAddresses, type Program } from '../web/assembler.js';
import { activateBoard, board, parseBoard } from '../web/board.js';
import { compile, ENTRY, projectInput, projectPath, type Build } from '../web/compiler.js';
import { Libraries } from '../web/github.js';
import { configPaths, isAsm, readLock } from '../web/ide-files.js';
import type { TestLocation, TestReport } from '../web/test-worker.js';
import { Op, request } from '../web/toolchain.js';
import type { BoardRun, EngineRequest } from './engine.js';
import type { Frame } from '../web/board-worker.js';
import { Execution, format, location, relative, type Reply } from './engine-debug.js';

let active: Execution | undefined;

function failure(path: string, message: string, line = 1, col = 1): Reply {
  const d = {path: relative(path), message, line, col};
  return {ok: false, output: format(d), diagnostics: [d]};
}

type BoardFrame = {action:'boardFrame'; id:number; frame?: Frame; error?: string};
let peripherals: {
  apply: (frame:Frame)=>void;
  receive?: (data:BoardFrame)=>void;
} | undefined;

async function execute(command: EngineRequest, program: Program, addresses: LineAddresses, build?: Build): Promise<Reply> {
  if (board && (board.parts.length || board.nodes?.length || board.banks?.length)) {
    if (!command.interactive) return {ok:false, output:'Run this program interactively to authorize its peripherals.'};
    active = new Execution(command.entry, program, addresses, build);
    peripherals = {apply:active.attachBoard(board)};
    const debug = build && {
      locations: build.locations.map(at => ({line:at.line})),
      analysis: {functions: new Map(
        Array.from(build.analysis?.functions ?? [], ([key,{entry,end}])=>[key,{entry,end}]),
      )},
    };
    return advanceBoard(active, command, {board, program, build:debug});
  }
  active = new Execution(command.entry, program, addresses, build);
  return advance(command);
}

// The main thread obtains consent and owns the board worker. Only CPU
// state and memory changes cross back into the debugger. No workspace TS executes here.
function advanceBoard(cpu: Execution, command: EngineRequest, image?: BoardRun['image']) {
  const {id, action} = command;
  const run: BoardRun = {id, image, stops:[...cpu.stops(command.breakpoints)]};
  const device = peripherals!;
  let lastProgress = -Infinity;
  return new Promise<Reply>(resolve => {
    device.receive = data => {
      if (id !== data.id) return;
      try {
        if (!data.frame) throw Error(data.error || 'Board stopped.');
        device.apply(data.frame);
        if (!data.frame.reason && action !== 'debug') {
          const now = performance.now();
          if (now - lastProgress >= 130) {
            self.postMessage({progress:{id, ...cpu.boardStatus(action, data.frame)}});
            lastProgress = now;
          }
          return;
        }
        const reply = cpu.boardStatus(action, data.frame);
        snapshot = {cpu,id};
        if (!reply.paused) active = undefined;
        resolve(reply);
      } catch (error) {
        active = undefined;
        resolve({ok:false,output:error instanceof Error ? error.message : String(error)});
      }
      device.receive = undefined;
    };
    self.postMessage({board:run});
  });
}

let snapshot: {cpu:Execution, id:number} | undefined;
let pause = false;
let speed = 0;

async function advance(command: EngineRequest): Promise<Reply> {
  if (!active) return {ok: false, output: 'Start debugging before stepping or continuing.'};
  const cpu = active;
  if (peripherals) return advanceBoard(cpu, command);
  let current = command;
  const running = command.action === 'run' || command.action === 'continue';
  let remaining = 10_000_000, lastProgress = 0;
  let labels: Reply['labels'];
  for (;;) {
    const start = performance.now();
    const budget = running ? Math.min(remaining, speed ? Math.max(1,Math.floor(speed / 40)) : 50_000,50_000) : remaining;
    const result = cpu.advance(current,budget);
    labels ??= result.labels;
    remaining -= budget;
    if (!result.yielded || !remaining || pause) {
      if (!result.paused) active = undefined;
      snapshot = {cpu,id:command.id};
      if (result.yielded && !remaining) result.output = 'Instruction limit reached. ' + result.output;
      return {...result,labels,yielded:false};
    }
    // A bounded slice lets the worker receive Pause while a program runs.
    if (start - lastProgress >= 130) {
      self.postMessage({progress:{id:command.id,...result,labels}});
      lastProgress = start;
    }
    const delay = speed ? Math.max(0,1000 * budget / speed - (performance.now() - start)) : 0;
    const due = performance.now()+delay;
    do { await new Promise(resolve => setTimeout(resolve, Math.min(delay,25))); }
    while (performance.now() < due && !pause);
    if (pause) {
      snapshot={cpu,id:command.id};
      return {...result,labels,yielded:false};
    }
    current = {...command,action:'continue'};
  }
}

function testResult(report: TestReport, entry: string, root: string, library?: string): Reply {
  const diagnostic = ({file, at, reason}: TestLocation) => {
    const path = !file || file === ENTRY || (library && file === '/lib.mbr')
      ? library ? root + library : entry
      : projectPath(file, root);
    return {path: relative(path), line: at.line, col: at.col, message: reason};
  };
  const diagnostics = report.diagnostics.map(diagnostic);
  if (diagnostics.length) return {ok: false, output: diagnostics.map(format).join('\n'), diagnostics};
  const rows = report.cases.map(test => {
    if (!test.failure) return 'PASS  ' + test.name;
    const d = diagnostic(test.failure);
    diagnostics.push(d);
    return 'FAIL  ' + test.name + '\n' + format(d);
  });
  const summary = rows.length ? (rows.length - diagnostics.length) + ' passed · ' + diagnostics.length + ' failed'
    : 'No tests found. Add @test fn name() { … } to ' + relative(entry) + ' or a module.';
  return {ok: !diagnostics.length, output: [summary, ...rows].join('\n'), diagnostics};
}

// Preserve a resolved commit across routine checks. Changing projects or
// editing dependency metadata resets the cache before resolving again.
let libraries: {key: string; value: Libraries} | undefined;

async function processRequest(command: EngineRequest): Promise<Reply> {
  const {action, files, entry: selected} = command;
  if (['step','continue','into','over','out'].includes(action)) return advance(command);
  const start = action === 'run' || action === 'debug';
  if (start) { active = undefined; snapshot = undefined; peripherals = undefined; }
  const entry = '/' + relative(selected);
  const workspace = new Map(Object.entries(files).map(([p, text]) => ['/' + relative(p), text]));
  const source = workspace.get(entry);
  if (source === undefined || !/\.(mbr|ember|asm|emberasm|s)$/i.test(entry)) {
    return {ok: false, output: 'Choose an Ember or assembly entry file.'};
  }
  const boardPath = workspace.has('/board.toml') ? '/board.toml' : '/board.json';
  const config = workspace.get(boardPath);
  try { activateBoard(config === undefined ? undefined : parseBoard(config)); }
  catch (error) { return failure(boardPath, String(error)); }

  if (isAsm(entry)) {
    if (action === 'test') return {ok: false, output: 'Select an Ember entry file to run tests.'};
    const addresses: LineAddresses = [];
    let program: Program;
    try { program = assemble(source, addresses); }
    catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      const match = /^Line (\d+):\s*/i.exec(text);
      return failure(entry, match ? text.slice(match[0].length) : text, match ? +match[1] : 1);
    }
    const result = start ? await execute(command, program, addresses)
      : {ok: true, output: 'Assembled ' + selected + ' · ' + program.words.length + ' words'};
    return {...result, assembly: source};
  }

  const {manifest, lock} = configPaths(entry);
  const key = JSON.stringify([entry, ...[...workspace].filter(([p]) => /\/ember\.(toml|workspace\.toml|lock)$/.test(p))]);
  if (libraries?.key !== key) {
    try {
      const pins = readLock(workspace.has(manifest) ? workspace.get(lock) : undefined);
      libraries = {key, value: new Libraries(new Map(), pins)};
    } catch (error) { return failure(lock, 'Invalid ember.lock. ' + String(error)); }
  }
  const lib = libraries.value;
  workspace.delete(entry);
  workspace.delete('/board.toml');
  workspace.delete('/board.json');
  for (const path of workspace.keys()) if (isAsm(path) || /\.ts$/i.test(path)) workspace.delete(path);
  for (;;) {
    for (const [path, text] of lib.files) workspace.set(path, text);
    let missing: string;
    if (action === 'test') {
      const {root, input, library} = projectInput(source, workspace, entry, undefined, lib.pins);
      const report = request<TestReport>(Op.Test, JSON.stringify(input), Number(!!library));
      if (!report.missing) return testResult(report, entry, root, library);
      missing = report.missing;
    } else {
      const build = compile(source, workspace, undefined, entry, lib.pins);
      if (!build.missing) {
        const definitions = Object.fromEntries(Object.entries(build.definitions).map(
          ([name, span]) => [name, location(build, entry, span)]));
        const package_aliases = build.packageAliases?.map(({files, redirects}) => ({files: files.map(relative), redirects}));
        const metadata = {definitions, package_aliases, assembly: build.assembly};
        const diagnostics = build.diagnostics.map(d => ({
          path: relative(d.at.file || entry), line: d.at.line, col: d.at.col, message: d.reason,
        }));
        if (diagnostics.length) return {...metadata, ok: false, diagnostics, output: diagnostics.map(format).join('\n')};
        if (!build.program) {
          const output = start ? 'Choose an executable entry file to run.' : 'Checked ' + selected + ' · library';
          return {...metadata, ok: !start, output};
        }
        if (start) return {...metadata, ...await execute(command, build.program, build.addresses, build)};
        return {...metadata, ok: true, output: 'Compiled ' + selected + ' · ' + build.program.words.length + ' words'};
      }
      missing = build.missing;
    }
    if (lib.files.has(missing)) return failure(entry, 'Could not resolve ' + missing);
    await lib.load(missing);
  }
}

type Control = BoardFrame | {action:'read'; id:number; base:number} | {action:'pause'} | {action:'speed'; speed:number};
self.onmessage = async ({data}: MessageEvent<EngineRequest|Control>) => {
  if (data.action === 'boardFrame') {
    if (peripherals?.receive) peripherals.receive(data);
    // Device controls can update memory while paused, before the next step.
    else if (data.frame && snapshot?.id === data.id) peripherals?.apply(data.frame);
    return;
  }
  if (data.action === 'read') {
    if (snapshot?.id === data.id) self.postMessage({page:{id:data.id,base:data.base,bytes:snapshot.cpu.readMemory(data.base,256)}});
    return;
  }
  if (data.action === 'pause') { pause = true; return; }
  if (data.action === 'speed') { speed = data.speed >>> 0; return; }
  pause = false;
  speed = data.speed ?? 0;
  try { self.postMessage({id: data.id, ...await processRequest(data)}); }
  catch (error) {
    self.postMessage({id: data.id, ok: false, output: error instanceof Error ? error.message : String(error)});
  }
};
self.postMessage(null);
