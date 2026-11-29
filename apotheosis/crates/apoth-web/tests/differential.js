// SPDX-License-Identifier: AGPL-3.0-only
// Driver for tests/differential.rs: instantiates the apoth-web wasm (built with the `probe`
// feature) and replays the plan the Rust test wrote, using only the module's C ABI. No
// packages. usage: node differential.js <apoth_web.wasm> <plan.json>  -> result JSON on stdout.
'use strict';
const fs = require('fs');
const [, , wasmPath, planPath] = process.argv;
const mod = new WebAssembly.Module(fs.readFileSync(wasmPath));
const plan = JSON.parse(fs.readFileSync(planPath, 'utf8'));
const enc = new TextEncoder();
const dec = new TextDecoder('utf-8');
const unhex = (h) => Uint8Array.from(Buffer.from(h, 'hex'));
const hex = (u) => Buffer.from(u).toString('hex');

class Api {
  constructor() {
    this.x = new WebAssembly.Instance(mod, {}).exports;
    this.h = this.x.apw_session_new();
  }
  mem() { return new Uint8Array(this.x.memory.buffer); }
  put(bytes) {
    const p = this.x.apw_alloc(bytes.length);
    this.mem().set(bytes, p);
    return p;
  }
  // call f(ptr, len) with `bytes` in module memory, then release it
  withBytes(bytes, f) {
    const p = this.put(bytes);
    try { return f(p, bytes.length); } finally { this.x.apw_free(p); }
  }
  result(n) {
    const p = this.x.apw_result_ptr();
    return this.mem().slice(p, p + n);
  }
  words(n) {
    const p = this.x.apw_words_ptr();
    return new Uint32Array(this.x.memory.buffer.slice(p, p + n * 4));
  }
}

const NAMES = ['bold', 'faint', 'italic', 'blink', 'inverse', 'invisible', 'strike', 'overline'];
const UL = ['none', 'single', 'double', 'curly', 'dotted', 'dashed'];
const WIDE = ['narrow', 'wide', 'tail', 'head'];
const colour = (w) => {
  const tag = w >>> 24;
  if (tag === 0) return 'default';
  if (tag === 1) return 'p' + (w & 0xff);
  return '#' + (w & 0xffffff).toString(16).padStart(6, '0');
};
const text = (cps) => {
  let s = '';
  for (const c of cps) if (c <= 0x10ffff && !(c >= 0xd800 && c <= 0xdfff)) s += String.fromCodePoint(c);
  return s;
};

// One render read-out (layout: src/render.rs), cells already in canonical form.
const HDR = 12, PAL = 256, CW = 5;
function readOut(a, pane, back) {
  const n = a.x.apw_render(a.h, pane, back);
  if (n === 0) return null;
  const w = a.words(n);
  const rows = w[0], cols = w[1];
  const cellBase = HDR + PAL;
  const clusterBase = cellBase + rows * cols * CW;
  const cellText = (o) => {
    const g = w[o];
    if (g & 0x80000000) {
      const at = clusterBase + (g & 0x7fffffff);
      return text(w.subarray(at + 1, at + 1 + w[at]));
    }
    return g !== 0 ? text([g]) : '';
  };
  const canonRows = [];
  const textRows = [];
  for (let y = 0; y < rows; y++) {
    const cs = [];
    let tx = '';
    for (let x = 0; x < cols; x++) {
      const o = cellBase + (y * cols + x) * CW;
      const fl = w[o + 4];
      const wide = (fl >>> 19) & 3;
      const ch = cellText(o);
      if (wide < 2) tx += ch === '' ? ' ' : ch;
      if (w[o] === 0 && w[o + 1] === 0 && w[o + 2] === 0 && w[o + 3] === 0 && fl === 0) { cs.push(''); continue; }
      const attrs = NAMES.filter((_, i) => fl & (1 << i)).sort().join(',');
      let link = '';
      if (fl & (1 << 21)) link = 'L' + dec.decode(a.result(a.x.apw_link(a.h, pane, back, y, x)));
      cs.push([ch, WIDE[wide], colour(w[o + 1]), colour(w[o + 2]), colour(w[o + 3]), UL[(fl >>> 16) & 7], attrs, link].join('\x1f'));
    }
    canonRows.push(cs.join('\x1e'));
    textRows.push(tx.replace(/ +$/, ''));
  }
  return {
    rows, cols, cells: canonRows, text: textRows,
    cursor: { row: w[2], col: w[3], visible: !!(w[4] & 1), shape: ((w[4] >>> 4) & 3) * 2 + ((w[4] >>> 8) & 1 ? 1 : 2) },
    alt: !!(w[5] & 1), hold: !!(w[5] & 2), hist: w[6],
  };
}

// scrollback through the scrolled read-out at a sample of offsets: [back, history rows' text]
function histSamples(a, pane, r) {
  if (r.alt || r.hist === 0) return [];
  const backs = new Set([r.hist, 1, r.hist >> 1]);
  const step = Math.max(1, Math.floor(r.hist / 10));
  for (let b = r.hist; b >= 1; b -= step) backs.add(b);
  const out = [];
  for (const back of [...backs].filter((b) => b >= 1 && b <= r.hist).sort((x, y) => x - y)) {
    const s = readOut(a, pane, back);
    const rowsOut = [];
    for (let y = 0; y < s.rows; y++) if (r.hist - back + y < r.hist) rowsOut.push([r.hist - back + y, s.text[y]]);
    out.push([back, rowsOut]);
  }
  return out;
}

function lpList(bytes) {
  const out = [];
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  for (let i = 0; i < bytes.length;) {
    const l = dv.getUint32(i, true); i += 4;
    out.push(dec.decode(bytes.subarray(i, i + l))); i += l;
  }
  return out;
}

function takeReplies(a, pane) { return hex(a.result(a.x.apw_pane_take_replies(a.h, pane))); }
function takeEvents(a, pane) { return lpList(a.result(a.x.apw_pane_take_events(a.h, pane))); }
function feed(a, pane, bytes, at) {
  a.withBytes(bytes, (p, n) => a.x.apw_pane_feed(a.h, pane, p, n, at));
}

function observe(a, pane, op, at) {
  const r = readOut(a, pane, 0);
  const o = {
    name: op.name, rows: r.rows, cols: r.cols, cells: r.cells, cursor: r.cursor,
    alt: r.alt, hold: r.hold,
  };
  // scrollback: the primary screen's history even while the alternate screen shows
  o.scrollback = [];
  for (let i = 0; ; i++) {
    const m = a.x.apw_pane_history_row(a.h, pane, i);
    if (m < 0) break;
    o.scrollback.push(dec.decode(a.result(m)));
  }
  // the scrolled read-out must agree with the direct history read
  o.histSamples = histSamples(a, pane, r);
  for (const [, rowsOut] of o.histSamples) {
    for (const [abs, tx] of rowsOut) {
      if (tx !== o.scrollback[abs]) { o.readoutHistoryMismatch = abs; break; }
    }
  }
  o.images = lpList(a.result(a.x.apw_pane_placements(a.h, pane)));
  o.replies = takeReplies(a, pane);
  o.events = takeEvents(a, pane);
  o.modes = [];
  for (const q of op.modes) {
    feed(a, pane, unhex(q), at);
    o.modes.push(takeReplies(a, pane));
    takeEvents(a, pane);
  }
  return o;
}

function runTerm(run) {
  const a = new Api();
  const pane = 1;
  a.x.apw_pane_open(a.h, pane, run.rows, run.cols, run.version[0], run.version[1], run.version[2]);
  const obs = [];
  let clock = 0;
  for (const op of run.ops) {
    switch (op.t) {
      case 'feed': clock = op.at; feed(a, pane, unhex(op.hex), op.at); break;
      case 'resize': a.x.apw_pane_resize(a.h, pane, op.rows, op.cols); break;
      case 'discard': takeReplies(a, pane); takeEvents(a, pane); break;
      case 'obs': obs.push(observe(a, pane, op, clock)); break;
      default: throw new Error('bad op ' + op.t);
    }
  }
  return obs;
}

// a recorded server stream, delivered in `chunk`-byte pieces through the mux entry point
function runMux(run) {
  const a = new Api();
  const stream = new Uint8Array(fs.readFileSync(run.file));
  const step = run.chunk === 0 ? stream.length : run.chunk;
  let st = 0;
  for (let i = 0; i < stream.length; i += step) {
    const piece = stream.subarray(i, Math.min(i + step, stream.length));
    st |= a.withBytes(piece, (p, n) => a.x.apw_feed_mux(a.h, p, n, 5));
  }
  const ids = [];
  for (let i = 0; i < a.x.apw_pane_count(a.h); i++) ids.push(a.x.apw_pane_id(a.h, i));
  const r = readOut(a, 1, 0);
  const out = { status: st, panes: ids };
  if (r) {
    out.rows = r.rows; out.cols = r.cols; out.cells = r.cells; out.cursor = r.cursor;
    out.alt = r.alt; out.hold = r.hold; out.histSamples = histSamples(a, 1, r);
  }
  return out;
}

function runKeys(run) {
  const a = new Api();
  const pane = 1;
  a.x.apw_pane_open(a.h, pane, 24, 80, 0, 0, 0);
  const out = [];
  for (const c of run.cases) {
    feed(a, pane, unhex(c.setup), 0);
    const modes = c.setup;
    let n;
    switch (c.t) {
      case 'key':
        n = a.withBytes(enc.encode(c.text), (p, l) =>
          a.x.apw_key(a.h, pane, c.code, c.mods, c.kind, p, l, c.shifted, c.base));
        break;
      case 'text': n = a.withBytes(enc.encode(c.text), (p, l) => a.x.apw_text(a.h, pane, p, l)); break;
      case 'paste': n = a.withBytes(unhex(c.hex), (p, l) => a.x.apw_paste(a.h, pane, p, l)); break;
      case 'mouse': n = a.x.apw_mouse(a.h, pane, c.button, c.kind, c.mods, c.col, c.row, c.px, c.py); break;
      default: throw new Error('bad case');
    }
    out.push(hex(a.result(n)));
    feed(a, pane, unhex(c.reset), 0);
    takeReplies(a, pane); takeEvents(a, pane);
    void modes;
  }
  return out;
}

// the record encoders, byte for byte
function runEncoders(run) {
  const a = new Api();
  const out = {};
  out.hello = hex(a.result(a.withBytes(enc.encode(run.client), (p, l) => a.x.apw_encode_hello(p, l))));
  out.attach = hex(a.result(a.x.apw_encode_attach()));
  out.detach = hex(a.result(a.x.apw_encode_detach()));
  out.resync = hex(a.result(a.x.apw_encode_resync(run.pane)));
  out.resize = hex(a.result(a.x.apw_encode_resize(run.pane, run.rows, run.cols, run.cw, run.ch)));
  out.input = hex(a.result(a.withBytes(unhex(run.hex), (p, l) => a.x.apw_encode_input(run.pane, p, l))));
  out.abi = a.x.apw_abi_version();
  return out;
}

const results = plan.runs.map((run) => {
  try {
    const r = { id: run.id };
    if (run.kind === 'term') r.obs = runTerm(run);
    else if (run.kind === 'mux') r.mux = runMux(run);
    else if (run.kind === 'keys') r.keys = runKeys(run);
    else if (run.kind === 'enc') r.enc = runEncoders(run);
    return r;
  } catch (e) {
    return { id: run.id, error: String(e && e.stack || e) };
  }
});
process.stdout.write(JSON.stringify(results));
