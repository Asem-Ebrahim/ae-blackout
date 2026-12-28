import blog from '../../examples/blog/compose.yml';
import shop from '../../examples/shop/compose.yml';
import shopNginx from '../../examples/shop/nginx.conf';
import { City } from './city';
import { Engine } from './engine';
import { headline, percent } from './story';
import { FAULT_AT, LENGTH_S, STEP_S, type Finding, type Proof, type Reading, type Scenario, type SourceFile, type Summary, type Timeline } from './types';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const make = <K extends keyof HTMLElementTagNameMap>(tag: K, className = '', text = '') => {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text) e.textContent = text;
  return e;
};

const EXAMPLES: Record<string, SourceFile[]> = {
  shop: [{ name: 'compose.yml', text: shop }, { name: 'nginx.conf', text: shopNginx }],
  blog: [{ name: 'compose.yml', text: blog }],
};
const NORMAL: Scenario = { kind: 'nothing', n: 0, what: 'A normal day' };
const SPEED = 3;

let files: SourceFile[] = structuredClone(EXAMPLES.shop);
let open = 0;
let rps = 200;
let reading: Reading | null = null;
let current: Scenario = NORMAL;
let run: Timeline | null = null;
let ghost: { run: Timeline; what: string } | null = null;
let proofs: Proof[] = [];
let summaries = new Map<string, Summary>();
let step = 0;
let playing = true;
/** Answers to older questions are dropped. */
let version = 0, picked = 0;

const front = new Engine(), back = new Engine();
const calm = matchMedia('(prefers-reduced-motion: reduce)');

const editor = $<HTMLTextAreaElement>('editor');
const gutter = $('gutter');
const chart = $<HTMLCanvasElement>('chart');
const seek = $<HTMLInputElement>('seek');

let city: City | null = null;
try {
  city = new City($<HTMLCanvasElement>('scene'), $('labels'));
  city.onFrame = tick;
  city.onPick = (service) => {
    const s = reading?.system.services[service];
    if (!s) return;
    const crash = reading!.scenarios.find((x) => x.kind === 'crash' && x.n === service);
    show(s.file, s.line);
    if (crash) choose(crash);
  };
} catch {
  // The page still works without 3D graphics.
  document.body.classList.add('flat');
  let last = performance.now();
  setInterval(() => { const now = performance.now(); tick((now - last) / 1000); last = now; }, 100);
}

const key = (s: Scenario) => `${s.kind}:${s.n}`;
const number = (s: Scenario) => (reading ? reading.scenarios.findIndex((x) => key(x) === key(s)) + 1 : 0);

// ---- Time

function tick(delta: number): { run: Timeline | null; step: number } {
  if (run && playing) {
    step = Math.min(run.ok.length - 1, step + (delta * SPEED) / STEP_S);
    if (step >= run.ok.length - 1) setPlaying(false);
    paint();
  }
  return { run, step };
}

function setPlaying(on: boolean): void {
  playing = on;
  $('play').classList.toggle('playing', on);
  const ended = !!run && step >= run.ok.length - 1;
  $('play').setAttribute('aria-label', on ? 'Pause' : ended ? 'Play again' : 'Play');
}

let spoken = '';
function paint(): void {
  if (!run || !reading) return;
  const i = Math.floor(step), time = i * STEP_S;
  let ok = 0, bad = 0, slowest = 0;
  for (let k = Math.max(0, i - 3); k <= i; k++) {
    ok += run.ok[k];
    bad += run.failed[k];
    slowest = Math.max(slowest, run.p95[k]);
  }
  const served = ok + bad ? ok / (ok + bad) : i < 4 ? 1 : 0;
  const text = headline(reading.system, current, run.summary, time, served);
  if (text !== spoken) $('headline').textContent = spoken = text;
  $('served').textContent = percent(served * 100);
  $('served').classList.toggle('bad', served < 0.95);
  $('wait').textContent = ok ? (slowest >= 1000 ? `${(slowest / 1000).toFixed(1)} s` : `${slowest} ms`) : 'forever';
  $('clock').textContent = `0:${String(Math.floor(time)).padStart(2, '0')}`;
  if (document.activeElement !== seek || playing) seek.value = String(i);
  seek.setAttribute('aria-valuetext', `Second ${Math.floor(time)}, ${percent(served * 100)} served`);
  draw();
}

function draw(): void {
  if (!run) return;
  const w = chart.clientWidth, h = chart.clientHeight, ratio = Math.min(devicePixelRatio, 2);
  if (!w || !h) return;
  if (chart.width !== Math.round(w * ratio) || chart.height !== Math.round(h * ratio)) {
    chart.width = Math.round(w * ratio);
    chart.height = Math.round(h * ratio);
  }
  const x = chart.getContext('2d')!;
  x.setTransform(ratio, 0, 0, ratio, 0, 0);
  x.clearRect(0, 0, w, h);
  const n = run.ok.length, at = (i: number) => (i / (n - 1)) * w;
  const smooth = (list: number[], i: number) => (list[Math.max(0, i - 1)] + list[i] + list[Math.min(n - 1, i + 1)]) / 3;
  const total = (r: Timeline, i: number) => smooth(r.ok, i) + smooth(r.failed, i);
  let top = 1;
  for (let i = 0; i < n; i++) top = Math.max(top, total(run, i), ghost ? smooth(ghost.run.ok, i) : 0);
  const y = (v: number) => h - (v / top) * (h - 6);
  const area = (low: (i: number) => number, high: (i: number) => number, color: string, until: number) => {
    x.save();
    x.beginPath();
    x.rect(0, 0, at(until), h);
    x.clip();
    x.beginPath();
    x.moveTo(0, y(low(0)));
    for (let i = 0; i < n; i++) x.lineTo(at(i), y(high(i)));
    for (let i = n - 1; i >= 0; i--) x.lineTo(at(i), y(low(i)));
    x.fillStyle = color;
    x.fill();
    x.restore();
  };
  if (current.kind !== 'nothing') {
    const service = reading?.system.services[current.n];
    const end = current.kind !== 'crash' ? 35 : service?.restart ? 20 : LENGTH_S;
    x.fillStyle = 'rgba(255,255,255,.055)';
    x.fillRect((FAULT_AT / LENGTH_S) * w, 0, ((end - FAULT_AT) / LENGTH_S) * w, h);
  }
  const ok = (i: number) => smooth(run!.ok, i), all = (i: number) => total(run!, i);
  // What is still to come is faint.
  area(() => 0, ok, 'rgba(255,185,90,.22)', n - 1);
  area(ok, all, 'rgba(255,90,77,.2)', n - 1);
  area(() => 0, ok, '#ffb95a', step);
  area(ok, all, '#ff5a4d', step);
  if (ghost) {
    x.beginPath();
    for (let i = 0; i < n; i++) x.lineTo(at(i), y(smooth(ghost.run.ok, i)));
    x.setLineDash([4, 4]);
    x.lineWidth = 1.5;
    x.strokeStyle = '#e8edf7';
    x.stroke();
    x.setLineDash([]);
  }
  x.fillStyle = '#e8edf7';
  x.fillRect(Math.min(w - 2, at(step)), 0, 2, h);
}

// ---- Questions to the engine

const fail = (e: unknown) => {
  $('error').textContent = e instanceof Error ? e.message : String(e);
  $('error').hidden = false;
};

async function read(keep: boolean): Promise<void> {
  const mine = ++version;
  picked++;
  front.reset();
  back.reset();
  try {
    const next = await front.ask<Reading>('read', rps, '', files);
    if (mine !== version) return;
    reading = next;
    run = null;
    $('error').hidden = true;
    city?.build(next.system);
    summaries = new Map();
    const same = next.scenarios.find((s) => key(s) === key(current));
    $('notes').replaceChildren(...next.system.notes.map((n) => make('li', '', n)));
    listScenarios();
    listFindings();
    numbers();
    choose(same ?? NORMAL, keep);
    compare(mine);
  } catch (e) {
    if (mine === version) fail(e);
  }
}

/** Fills in the result beside every scenario, one after the other. */
async function compare(mine: number): Promise<void> {
  const list = [NORMAL, ...reading!.scenarios];
  for (const s of list) {
    try {
      const r = await back.ask<Summary>('summary', rps, list.indexOf(s), files);
      if (mine !== version) return;
      summaries.set(key(s), r);
      listScenarios();
    } catch (e) {
      return fail(e);
    }
  }
}

async function choose(s: Scenario, keepGhost = false): Promise<void> {
  if (!reading) return;
  const mine = ++picked;
  front.reset();
  current = s;
  if (!keepGhost) ghost = null;
  proofs = [];
  listScenarios();
  listFindings();
  try {
    const n = number(s);
    const next = await front.ask<Timeline>('run', rps, n, files);
    if (mine !== picked) return;
    run = next;
    // A little normal life first, so that the change is visible.
    step = s.kind === 'nothing' ? 0 : (FAULT_AT - 5) / STEP_S;
    if (calm.matches) step = run.ok.length - 1;
    $('before').textContent = ghost ? `Before: ${percent(ghost.run.summary.success)} served. Now: ${percent(run.summary.success)}.` : '';
    setPlaying(!calm.matches);
    paint();
    if (run.summary.verdict === 'holds') return;
    const found = await front.ask<Proof[]>('prove', rps, n, files);
    if (mine !== picked) return;
    proofs = found;
    listFindings();
  } catch (e) {
    if (mine === picked) fail(e);
  }
}

async function change(which: number | 'all'): Promise<void> {
  try {
    const texts = await front.ask<string[]>('fix', rps, which, files);
    if (run) ghost = { run, what: current.what };
    files = files.map((f, i) => ({ ...f, text: texts[i] }));
    fill();
    await read(true);
    $('headline').scrollIntoView({ block: 'nearest', behavior: calm.matches ? 'auto' : 'smooth' });
  } catch (e) {
    fail(e);
  }
}

// ---- Lists

function listScenarios(): void {
  if (!reading) return;
  const list = $('scenarios');
  const focused = (document.activeElement as HTMLElement | null)?.dataset?.scenario;
  list.replaceChildren(...[NORMAL, ...reading.scenarios].map((s) => {
    const b = make('button', 'scenario');
    b.type = 'button';
    b.dataset.scenario = key(s);
    b.setAttribute('aria-pressed', String(key(s) === key(current)));
    b.append(make('span', '', s.what));
    const r = summaries.get(key(s));
    b.append(make('span', `result ${r ? r.verdict.replace(' ', '-') : 'open'}`, r ? r.verdict : '…'));
    b.addEventListener('click', () => choose(s));
    const li = make('li');
    li.append(b);
    return li;
  }));
  if (focused) list.querySelector<HTMLElement>(`[data-scenario="${focused}"]`)?.focus({ preventScroll: true });
  const done = [...summaries.values()];
  const down = done.filter((r) => r.verdict === 'stays down').length;
  const all = done.length === reading.scenarios.length + 1;
  $('tally').textContent = !all ? 'Trying every fault…' : down ? `${down} of ${done.length - 1} leave the site down for good` : 'The site survives all of them';
  $('tally').classList.toggle('bad', all && down > 0);
}

function listFindings(): void {
  if (!reading) return;
  const { findings } = reading;
  const proof = new Map(proofs.map((p) => [p.finding, p]));
  const order = findings.map((f, i) => ({ f, i, p: proof.get(i) }));
  // What helps against the fault on screen comes first.
  order.sort((a, b) => Number(!!b.p) - Number(!!a.p) || proofs.indexOf(a.p!) - proofs.indexOf(b.p!) || a.i - b.i);
  $('findings').replaceChildren(...order.map(({ f, i, p }) => finding(f, i, p)));
  const editable = findings.filter((f) => f.edits.length).length;
  const all = proof.get(null);
  $('fix-all').hidden = editable < 2;
  $('fix-all').textContent = `Make all ${editable} changes`;
  $('all-proof').textContent = all ? `Together they raise this from ${percent(all.before)} to ${percent(all.after)} served.` : '';
  $('clear').hidden = findings.length > 0;
}

function finding(f: Finding, i: number, p?: Proof): HTMLLIElement {
  const li = make('li', `finding ${f.level}`);
  li.append(make('h3', '', f.title), make('p', '', f.why));
  const where = make('button', 'where', `${f.file}, line ${f.line}`);
  where.type = 'button';
  where.addEventListener('click', () => show(f.file, f.line));
  li.append(where);
  if (f.edits.length) {
    const diff = make('div', 'diff');
    for (const e of f.edits) {
      if (e.before !== null) diff.append(make('code', 'old', e.before));
      for (const line of e.after.split('\n')) diff.append(make('code', 'new', e.before === null ? line.replace(/^ {4}/, '') : line));
    }
    const go = make('button', 'button', 'Change it');
    go.type = 'button';
    go.addEventListener('click', () => change(i));
    li.append(diff);
    if (p) li.append(make('p', 'proof', `Tested: ${percent(p.before)} becomes ${percent(p.after)} served, and the site ${p.verdict}.`));
    li.append(go);
  }
  return li;
}

// ---- Files

function fill(): void {
  open = Math.min(open, files.length - 1);
  editor.value = files[open].text;
  $('tabs').replaceChildren(...files.map((f, i) => {
    const b = make('button', '', f.name);
    b.type = 'button';
    b.setAttribute('aria-pressed', String(i === open));
    b.addEventListener('click', () => { open = i; fill(); });
    return b;
  }));
  editor.setAttribute('aria-label', `Contents of ${files[open].name}`);
  numbers();
}

function numbers(): void {
  const marks = new Map<number, string>();
  for (const f of [...(reading?.findings ?? [])].reverse()) if (f.file === files[open].name) marks.set(f.line, f.level);
  const n = editor.value.split('\n').length;
  gutter.replaceChildren(...Array.from({ length: n }, (_, i) => make('span', marks.get(i + 1) ?? '', String(i + 1))));
  gutter.scrollTop = editor.scrollTop;
}

function show(file: string, line: number): void {
  const i = files.findIndex((f) => f.name === file);
  if (i < 0) return;
  open = i;
  fill();
  $('setup').classList.remove('closed');
  $('toggle').setAttribute('aria-expanded', 'true');
  const lines = editor.value.split('\n');
  const from = lines.slice(0, line - 1).join('\n').length + (line > 1 ? 1 : 0);
  editor.focus({ preventScroll: true });
  editor.setSelectionRange(from, from + (lines[line - 1]?.length ?? 0));
  const height = parseFloat(getComputedStyle(editor).lineHeight);
  editor.scrollTop = Math.max(0, (line - 6) * height);
  editor.scrollLeft = 0;
  gutter.scrollTop = editor.scrollTop;
}

function replace(next: SourceFile[]): void {
  files = next;
  open = 0;
  reading = null;
  ghost = null;
  current = NORMAL;
  fill();
  read(false);
}

async function take(list: FileList | File[]): Promise<void> {
  const chosen = [...list].slice(0, 12);
  if (!chosen.length) return;
  if (chosen.some((f) => f.size > 500_000)) return fail('One of the files is larger than 500 KB.');
  const texts = await Promise.all(chosen.map(async (f) => ({ name: f.name, text: await f.text() })));
  texts.sort((a, b) => Number(/\.ya?ml$/i.test(b.name)) - Number(/\.ya?ml$/i.test(a.name)));
  $<HTMLSelectElement>('example').value = '';
  replace(texts);
}

let typing = 0;
editor.addEventListener('input', () => {
  files[open] = { ...files[open], text: editor.value };
  numbers();
  clearTimeout(typing);
  typing = window.setTimeout(() => { ghost = null; read(false); }, 600);
});
editor.addEventListener('scroll', () => (gutter.scrollTop = editor.scrollTop));
$('toggle').addEventListener('click', () => {
  const closed = $('setup').classList.toggle('closed');
  $('toggle').setAttribute('aria-expanded', String(!closed));
});
$<HTMLSelectElement>('example').addEventListener('change', (e) => {
  const chosen = EXAMPLES[(e.target as HTMLSelectElement).value];
  if (chosen) replace(structuredClone(chosen));
});
$('upload').addEventListener('click', () => $('picker').click());
$<HTMLInputElement>('picker').addEventListener('change', (e) => {
  const input = e.target as HTMLInputElement;
  take(input.files!);
  input.value = '';
});
addEventListener('dragover', (e) => e.preventDefault());
addEventListener('drop', (e) => {
  e.preventDefault();
  if (e.dataTransfer) take(e.dataTransfer.files);
});
$('copy').addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(files[open].text);
    $('copy').textContent = 'Copied';
  } catch {
    $('copy').textContent = 'Not allowed';
  }
  setTimeout(() => ($('copy').textContent = 'Copy file'), 1600);
});
$('fix-all').addEventListener('click', () => change('all'));
$('play').addEventListener('click', () => {
  if (!run) return;
  if (!playing && step >= run.ok.length - 1) step = 0;
  setPlaying(!playing);
});
seek.addEventListener('input', () => {
  setPlaying(false);
  step = Number(seek.value);
  setPlaying(false);
  paint();
});
const slider = $<HTMLInputElement>('rps');
// The slider is not even, because 10 and 2000 are both common.
const visitors = () => Math.round(10 * 200 ** (Number(slider.value) / 100));
slider.addEventListener('input', () => {
  $('rps-text').textContent = String(visitors());
  slider.setAttribute('aria-valuetext', `${visitors()} visitors a second`);
});
slider.addEventListener('change', () => { rps = visitors(); ghost = null; read(false); });
new ResizeObserver(() => draw()).observe(chart);

fill();
// The first thing to see is the reason why this exists.
current = { kind: 'crash', n: 5, what: 'db crashes' };
read(false);
