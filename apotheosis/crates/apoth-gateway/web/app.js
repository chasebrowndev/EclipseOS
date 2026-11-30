// SPDX-License-Identifier: AGPL-3.0-only
// The remote-shell page (ADR 0133). Elements are used by id; see index.html.
'use strict';
const g = cv.getContext('2d', { alpha: false }), enc = new TextEncoder();
const MONO = 'ui-monospace,"SF Mono",Menlo,monospace', N = 0x110000, SEN = '\u200b', PD = 4, ENDED = 'Your session ended.';
const sto = (k, v) => { try { return v === undefined ? localStorage.getItem(k) : localStorage.setItem(k, v); } catch { /* optional */ } };
const T = [900, 600, 300]; // reauth prompts: seconds left
let X, h = 0, pane = 0, ws, sess = '', end = 0, state = 'boot', retry = 0, rt, shown = 0, back = 0, tT, resT;
let fs = +sto('fs') || 13, cw = 8, ch = 16, base = 12, dpr = 1, rows = 0, cols = 0, sc = 0, sa = 0, raf = 0, want = 0;
let sentK = '', fKey = '', bgc = '', comp = '', composing = 0;
const pr = (e, v) => e.setAttribute('aria-pressed', !!v);
const ex = (v) => { menu.classList.toggle('on', !!v); bm.setAttribute('aria-expanded', !!v); };
const fmt = (s) => { s = Math.max(0, Math.round(s)); return (s / 60 | 0) + ':' + String(s % 60).padStart(2, '0'); };

async function load() {
	let r;
	const u = '/apoth_web.wasm';
	try { r = await WebAssembly.instantiateStreaming(fetch(u), {}); }
	catch { r = await WebAssembly.instantiate(await (await fetch(u)).arrayBuffer(), {}); }
	X = r.instance.exports;
}
const M = () => X.memory.buffer;
const res = (n) => new Uint8Array(M(), X.apw_result_ptr(), n);
function bytes(b, f) {
	const p = X.apw_alloc(b.length);
	new Uint8Array(M(), p, b.length).set(b);
	try { return f(p, b.length); } finally { X.apw_free(p); }
}
const str = (s, f) => bytes(enc.encode(s), f);
const send = (n) => { if (n && ws && ws.readyState === 1) ws.send(res(n)); };
function tx(n) {
	if (!n || !pane) return;
	bytes(res(n).slice(), (p, l) => send(X.apw_encode_input(pane, p, l)));
	if (back) { back = 0; paint(); }
}
const K = (code, mods, text) => tx(str(text || '', (p, l) => X.apw_key(h, pane, code, mods, 0, p, l, 0, 0)));
const raw = (s) => s && tx(str(s, (p, l) => X.apw_text(h, pane, p, l)));
function mods(c, a) { sc = c; sa = a; document.querySelectorAll('[data-m]').forEach((b) => pr(b, b.dataset.m === 'c' ? c : a)); }
function S(code, m = 0, text = '') {
	const c = sc;
	m |= (sc ? 4 : 0) | (sa ? 2 : 0); mods(0, 0);
	K(code, m, c ? '' : text);
}
function text(s) { if ((sc || sa) && [...s].length === 1) S(s.toLowerCase().codePointAt(0), 0, s); else raw(s); }
function diff(v) { // live Latin composition
	let i = 0;
	while (i < comp.length && i < v.length && comp[i] === v[i]) i++;
	for (let k = comp.length - i; k > 0; k--) K(N + 4, 0);
	raw(v.slice(i)); comp = v;
}
const typed = () => ta.value.split(SEN).join('');
const reset = () => { ta.value = SEN; };
const NK = { Escape: 1, Enter: 2, Tab: 3, Backspace: 4, Insert: 5, Delete: 6, ArrowLeft: 7, ArrowRight: 8, ArrowUp: 9, ArrowDown: 10, PageUp: 11, PageDown: 12, Home: 13, End: 14 };
ta.onkeydown = (e) => {
	if (e.isComposing || e.keyCode === 229 || e.metaKey || !pane) return;
	const m = (e.shiftKey ? 1 : 0) | (e.altKey ? 2 : 0) | (e.ctrlKey ? 4 : 0);
	let c = NK[e.key] || 0;
	if (!c && /^F\d\d?$/.test(e.key)) c = 0x100 + +e.key.slice(1);
	if (c) { e.preventDefault(); S(N + c, m); return; }
	if ([...e.key].length !== 1 || !(e.ctrlKey || e.altKey) || (e.ctrlKey && e.shiftKey && /^[cv]$/i.test(e.key))) return;
	e.preventDefault();
	S(e.key.toLowerCase().codePointAt(0), m, e.ctrlKey ? '' : e.key);
};
ta.oninput = (e) => {
	const t = e.inputType || '', v = typed();
	if (!composing && t.startsWith('delete')) K(N + 4, 0);
	else if (/^insert(LineBreak|Paragraph)/.test(t)) S(N + 2);
	else if (composing || e.isComposing) { if (/^[\x20-\x7e]*$/.test(v)) diff(v); return; }
	else text(v);
	reset();
};
ta.addEventListener('compositionstart', () => { composing = 1; comp = ''; });
ta.addEventListener('compositionend', (e) => {
	composing = 0;
	const v = e.data || typed();
	if (comp) diff(v); else text(v);
	comp = ''; reset();
});
ta.onpaste = (e) => { e.preventDefault(); paste(e.clipboardData && e.clipboardData.getData('text')); };
ta.onfocus = () => { reset(); pr(bk, 1); };
ta.onblur = () => pr(bk, 0);
const foc = () => ta.focus({ preventScroll: true });
const paste = (t) => { if (t && pane) tx(str(t, (p, l) => X.apw_paste(h, pane, p, l))); };

// extra keys: label, name, kind (n key, m modifier, p paste, else text), key id, repeats
const XK = [['Esc', 'Escape', 'n', 1], ['Tab', 'Tab', 'n', 3], ['Ctrl', 'Control, sticky', 'm', 'c'], ['Alt', 'Alt, sticky', 'm', 'a'],
	['←', 'Left', 'n', 7, 1], ['↓', 'Down', 'n', 10, 1], ['↑', 'Up', 'n', 9, 1], ['→', 'Right', 'n', 8, 1],
	['|', 'Pipe'], ['~', 'Tilde'], ['`', 'Backtick'], ['-', 'Minus'], ['/', 'Slash'], ['Paste', 'Paste clipboard', 'p']];
async function act(k) {
	if (k[2] === 'n') S(N + k[3]);
	else if (k[2] === 'm') k[3] === 'c' ? mods(!sc, sa) : mods(sc, !sa);
	else if (k[2] === 'p') { try { paste(await navigator.clipboard.readText()); } catch { say('Clipboard is blocked here'); } }
	else text(k[0]);
}
for (const k of XK) {
	const b = document.createElement('button');
	let t, held;
	b.className = 'k'; b.textContent = k[0]; b.setAttribute('aria-label', k[1]);
	if (k[2] === 'm') { b.dataset.m = k[3]; pr(b, 0); }
	if (k[4]) { // hold to repeat; a swipe cancels the pointer
		b.onpointerdown = () => { held = 0; t = setTimeout(() => { held = 1; act(k); t = setInterval(() => act(k), 70); }, 380); };
		b.onpointerup = b.onpointercancel = b.onpointerleave = () => { clearTimeout(t); clearInterval(t); };
	}
	b.onclick = () => { if (held) held = 0; else act(k); };
	xk.appendChild(b);
}

const hx = (c) => '#' + (c & 0xffffff).toString(16).padStart(6, '0');
const cp = (c) => (c > 0x10ffff || (c >= 0xd800 && c < 0xe000)) ? '\ufffd' : String.fromCodePoint(c);
function fit() {
	const r = stage.getBoundingClientRect();
	dpr = devicePixelRatio || 1; g.font = fs + 'px ' + MONO;
	const m = g.measureText('M'), a = m.fontBoundingBoxAscent, d = m.fontBoundingBoxDescent;
	cw = Math.max(1, Math.round(m.width * dpr)) / dpr; ch = Math.ceil((a + d) * dpr) / dpr; base = Math.round(a * dpr) / dpr;
	cv.width = Math.round(r.width * dpr); cv.height = Math.round(r.height * dpr);
	g.setTransform(dpr, 0, 0, dpr, 0, 0); fKey = '';
	cols = Math.max(2, Math.floor((r.width - 2 * PD) / cw)); rows = Math.max(1, Math.floor(r.height / ch));
	clearTimeout(resT); resT = setTimeout(() => resize(0), 120);
	paint();
}
function resize(force) {
	const k = rows + 'x' + cols + 'x' + cw;
	if (!pane || (!force && k === sentK)) return;
	sentK = k;
	send(X.apw_encode_resize(pane, rows, cols, Math.round(cw * dpr), Math.round(ch * dpr)));
}
function paint() { want = 1; if (!raf) raf = requestAnimationFrame(frame); }
function frame() {
	raf = 0;
	if (h && pane && (want || X.apw_pane_dirty(h, pane))) { want = 0; draw(); }
}
// box lines U+2500..2570 (masks l=1 r=2 u=4 d=8) and blocks U+2580..2593, drawn: font glyphs leave gaps
const BX = '33cc33cc33ccaaaa999966665555eeeeeeeeddddddddbbbbbbbb77777777ffffffffffffffff33cc3caaa999666555eeedddbbb777fffa956';
function box(c, x, y, w, ht, lw) {
	const R = (a, b, c2, d) => g.fillRect(x + a, y + b, c2, d), cx = w / 2, cy = ht / 2, k = c - 0x2580;
	if (k >= 0 && k < 20) {
		if (k > 16) { g.globalAlpha = (k - 16) / 4; R(0, 0, w, ht); g.globalAlpha = 1; }
		else if (k === 16) R(cx, 0, cx, ht);
		else if (k === 0) R(0, 0, w, cy);
		else if (k < 9) R(0, ht - ht * k / 8, w, ht * k / 8);
		else R(0, 0, w * (16 - k) / 8, ht);
		return 1;
	}
	const m = c >= 0x2500 && c <= 0x2570 ? parseInt(BX[c - 0x2500], 16) : 0, t = c > 0x254f && c < 0x256d ? lw * 2 : lw;
	const u = Math.floor((w - t) / 2 * dpr) / dpr, v = Math.floor((ht - t) / 2 * dpr) / dpr; // on whole device pixels, so joins don't double-blend
	if (m & 1) R(0, v, u + t, t);
	if (m & 2) R(u, v, w - u, t);
	if (m & 4) R(u, 0, t, v + t);
	if (m & 8) R(u, v, t, ht - v);
	return m;
}
function draw() {
	const n = X.apw_render(h, pane, back);
	if (!n) return;
	const w = new Uint32Array(M(), X.apw_words_ptr(), n), R = w[0], C = w[1], fl = w[5], dfg = w[9], dbg = w[10], CB = 268 + R * C * 5;
	back = w[7];
	if (fl & 2) return; // synchronized output holds the frame
	const lw = Math.max(1, Math.round(fs / 14 * dpr) / dpr);
	const col = (c, d) => { const t = c >>> 24; return t === 1 ? w[12 + (c & 255)] : t === 2 ? c & 0xffffff : d; };
	const glyph = (o) => {
		const gl = w[o];
		if (!gl || gl === 32) return '';
		if (gl & 0x80000000) { const at = CB + (gl & 0x7fffffff); return Array.from(w.subarray(at + 1, at + 1 + w[at]), cp).join(''); }
		return cp(gl);
	};
	const font = (f) => { const k = (f & 4 ? 'italic ' : '') + (f & 1 ? 'bold ' : '') + fs + 'px ' + MONO; if (k !== fKey) g.font = fKey = k; };
	if (bgc !== hx(dbg)) bgc = stage.style.background = hx(dbg);
	g.fillStyle = bgc; g.fillRect(0, 0, cv.width / dpr, cv.height / dpr);
	for (let y = 0; y < R; y++) {
		for (let x = 0; x < C; x++) {
			const o = 268 + (y * C + x) * 5, f = w[o + 4], wd = (f >>> 19) & 3, ul = (f >>> 16) & 7;
			if (wd > 1) continue;
			const px = PD + x * cw, py = y * ch, wc = wd ? 2 * cw : cw;
			let fg = col(w[o + 1], dfg), bg = col(w[o + 2], dbg);
			if (f & 16) [fg, bg] = [bg, fg];
			if (bg !== dbg) { g.fillStyle = hx(bg); g.fillRect(px, py, wc, ch); }
			g.fillStyle = hx(fg);
			if (!(f & 32) && !box(w[o], px, py, wc, ch, lw)) {
				const s = glyph(o);
				if (s) { font(f); g.globalAlpha = f & 2 ? .6 : 1; g.fillText(s, px, py + base); g.globalAlpha = 1; }
			}
			if (ul || f & 192) {
				g.fillStyle = g.strokeStyle = hx(col(w[o + 3], fg)); g.lineWidth = lw;
				const uy = Math.min(py + base + fs * .1 + 1, py + ch - lw);
				if (ul && ul < 3) { g.fillRect(px, uy, wc, lw); if (ul > 1) g.fillRect(px, uy - 2 * lw, wc, lw); }
				else if (ul) { g.beginPath(); g.setLineDash([lw * 2, lw * 2]); g.moveTo(px, uy); g.lineTo(px + wc, uy); g.stroke(); g.setLineDash([]); }
				if (f & 64) g.fillRect(px, py + base - fs * .3, wc, lw);
				if (f & 128) g.fillRect(px, py, wc, lw);
			}
		}
	}
	if ((w[4] & 1) && !back) { // cursor: block, underline or bar; hollow while the keyboard is away
		const cx = w[3], cy = w[2], o = 268 + (cy * C + cx) * 5, sh = (w[4] >> 4) & 3, px = PD + cx * cw, py = cy * ch;
		const wc = ((w[o + 4] >>> 19) & 3) === 1 ? 2 * cw : cw;
		g.fillStyle = g.strokeStyle = hx(w[11]); g.lineWidth = 1;
		if (sh === 0) {
			g.fillRect(px, py, wc, ch);
			const s = glyph(o);
			if (s) { font(w[o + 4]); g.fillStyle = hx(dbg); g.fillText(s, px, py + base); }
		} else g.fillRect(px, sh === 1 ? py + ch - 2 : py, sh === 1 ? wc : 2, sh === 1 ? 2 : ch);
	}
}
function setFs(v) {
	v = Math.min(32, Math.max(8, Math.round(v * 2) / 2));
	if (v === fs) return;
	fs = v; sto('fs', v); fv.textContent = v; fm.disabled = v <= 8; fp.disabled = v >= 32; fit();
}

// touch: drag scrolls history, tap raises the keyboard
const scroll = (r) => { back = Math.max(0, back + r); paint(); };
let ty = null;
cv.onpointerdown = (e) => { ty = e.clientY; cv.setPointerCapture(e.pointerId); };
cv.onpointermove = (e) => {
	const r = ty === null || e.pointerType === 'mouse' ? 0 : Math.trunc((e.clientY - ty) / ch);
	if (r) { ty += r * ch; scroll(r); }
};
cv.onpointerup = cv.onpointercancel = () => { ty = null; };
document.onmousedown = (e) => { if (e.target.closest('button,canvas')) e.preventDefault(); }; // keep the keyboard up
cv.onclick = () => { if (back) { back = 0; paint(); } foc(); };
cv.onwheel = (e) => { e.preventDefault(); scroll(-Math.sign(e.deltaY) * Math.max(1, Math.round(Math.abs(e.deltaY) / ch))); };

function connect() {
	clearTimeout(rt);
	if (h) X.apw_session_free(h);
	h = X.apw_session_new(); pane = 0; sentK = '';
	const s = ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/ws?session=' + encodeURIComponent(sess));
	s.binaryType = 'arraybuffer';
	s.onopen = () => { retry = 0; };
	s.onmessage = (e) => { if (s === ws) on(bytes(new Uint8Array(e.data), (p, l) => X.apw_feed_mux(h, p, l, performance.now()))); };
	s.onclose = () => { if (s === ws) { ws = 0; revive(); } };
}
function on(st) {
	if (st & 2) send(X.apw_encode_attach());
	if ((st & 4) || !pane) {
		const p = X.apw_pane_id(h, 0);
		if (p && p !== pane) { pane = p; setState('live'); resize(1); foc(); } else if (!p) pane = 0;
	}
	if (st & 8) say('The session refused this device');
	if ((st & 16) && ws) ws.close();
	if (st & 64) { const r = X.apw_lease_remaining(h); if (r >= 0) end = Date.now() + r * 1000; }
	if (st & 1) paint();
	send(X.apw_take_out(h));
}
async function stat() {
	try {
		const j = await (await fetch('/api/status')).json();
		if (j.unlocked) { end = Date.now() + j.remaining_s * 1000; sess = j.sessions[0].name; }
		return j;
	} catch { return { unlocked: Date.now() < end }; }
}
async function revive() { // socket gone: still unlocked? reopen
	if (state === 'locked') return;
	setState('rc');
	if ((await stat()).unlocked) rt = setTimeout(connect, Math.min(8000, 500 * 2 ** retry++)); else lockUi(ENDED);
}
function setState(s) {
	state = s;
	app.dataset.s = s;
	app.classList.toggle('rc', s !== 'live');
	sn.textContent = s === 'rc' ? 'Reconnecting…' : s === 'conn' ? 'Connecting…' : sess;
	sn.classList.toggle('prog', s === 'live');
}
function lockUi(msg) {
	state = 'locked'; clearTimeout(rt);
	const s = ws; ws = 0; if (s) s.close();
	if (h) { X.apw_session_free(h); h = 0; }
	pane = 0; bgc = stage.style.background = ''; g.clearRect(0, 0, cv.width, cv.height);
	ta.blur(); mods(0, 0); app.classList.remove('rc'); app.dataset.s = 'locked'; ex(0); rx.classList.remove('on');
	lt.textContent = 'Locked'; lm.textContent = msg; le.textContent = pw.value = ''; lock.classList.add('on');
}
function start(j) {
	sess = j.sessions[0].name; end = Date.now() + j.remaining_s * 1000; shown = 0;
	lock.classList.remove('on'); pw.value = tl.textContent = '';
	setState('conn'); fit(); connect();
}
async function post(path, pass) {
	const r = await fetch(path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ password: pass }) });
	return [r, await r.json().catch(() => ({}))];
}
const why = (r, j) => r.status === 401 ? 'Wrong password.' : r.status === 409 ? 'Too early to extend. Try later.'
	: r.status === 429 ? 'Too many tries. Try again in ' + fmt(j.retry_after_s) + '.'
	: j.error || 'Error ' + r.status;
function auth(f, i, e, url, done) {
	f.onsubmit = async (ev) => {
		ev.preventDefault();
		if (!i.value || f.busy) return;
		f.busy = 1; f.classList.add('busy'); e.textContent = '';
		try {
			const [r, j] = await post(url, i.value);
			if (r.ok) done(j); else if (j.error === 'locked') lockUi(ENDED); else { e.textContent = why(r, j); i.select(); }
		} catch { e.textContent = 'Cannot reach the gateway.'; }
		f.busy = 0; f.classList.remove('busy');
	};
}
auth(lock, pw, le, '/api/login', start);
auth(rx, rp, re, '/api/extend', (j) => { end = Date.now() + j.remaining_s * 1000; shown = 0; rd.click(); });
rd.onclick = () => { rx.classList.remove('on'); rp.value = re.textContent = ''; };
const ask = (left) => { rx.classList.add('on'); ex(0); rm.textContent = 'Session ends in ' + fmt(left) + '. Enter the master password to extend.'; };
ext.onclick = () => { ask((end - Date.now()) / 1000); rp.focus(); };
lk.onclick = async () => { try { await fetch('/api/lock', { method: 'POST' }); } catch { /* ends anyway */ } lockUi('Your panes keep running.'); };
bm.onclick = () => { ex(!menu.classList.contains('on')); tick(); };
bk.onclick = () => { if (document.activeElement === ta) ta.blur(); else foc(); };
fm.onclick = () => setFs(fs - 1);
fp.onclick = () => setFs(fs + 1);
document.onpointerdown = (e) => { if (menu.classList.contains('on') && !e.target.closest('#menu,#bm')) ex(0); };
function say(m) { tt.textContent = m; tt.className = 'on'; clearTimeout(tT); tT = setTimeout(() => { tt.className = ''; }, 2600); }

function tick() {
	if (state === 'locked' || state === 'boot') return;
	const left = Math.round((end - Date.now()) / 1000);
	tl.textContent = mt.textContent = fmt(left); tl.classList.toggle('low', left <= 300);
	ms.textContent = sess; fv.textContent = fs;
	if (left <= 0) { lockUi(ENDED); return; }
	const lvl = T.filter((t) => left <= t).length;
	if (lvl > shown || rx.classList.contains('on')) ask(left);
	shown = lvl;
}
setInterval(tick, 1000);
setInterval(() => { if (h && !document.hidden) on(X.apw_tick(h, performance.now())); }, 250);
document.addEventListener('visibilitychange', () => {
	if (document.hidden || ws || state === 'locked' || state === 'boot') return;
	tick(); clearTimeout(rt); retry = 0; revive();
});

// the visible viewport shrinks under the iOS keyboard
function vp() {
	const v = visualViewport;
	app.style.height = v.height + 'px'; app.style.transform = 'translateY(' + v.offsetTop + 'px)';
	app.classList.toggle('kb', v.height < innerHeight - 120);
	scrollTo(0, 0);
}
visualViewport.onresize = visualViewport.onscroll = vp;
// One pane has one size and the newest ask wins (T-21), so whichever device you are using claims
// it: on focus, or when the tab comes back, measure again and send the size even if it is unchanged.
const claim = () => { if (state === 'live') { fit(); resize(1); } };
addEventListener('focus', claim);
document.addEventListener('visibilitychange', () => { if (!document.hidden) claim(); });
new ResizeObserver(() => { if (state !== 'boot') fit(); }).observe(stage);
vp(); reset(); fv.textContent = fs; fm.disabled = fs <= 8; fp.disabled = fs >= 32;
(async () => {
	const [j] = await Promise.all([stat(), load().catch(() => { le.textContent = 'Terminal module failed to load.'; })]);
	state = 'locked'; app.dataset.s = 'locked';
	if (X && j.unlocked) start(j); else lock.classList.add('on');
})();
