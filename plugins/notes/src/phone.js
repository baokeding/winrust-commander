'use strict';
const $ = i => document.getElementById(i), say = document.body.dataset, doc = $('doc');
let name = '', ver = '0', dirty = false, busy = null, timer = 0, gen = 0;
const post = (u, body) => fetch(u, { method: 'POST', headers: { 'X-Notes': '1' }, body });
const enc = encodeURIComponent;

let ofTasks = false;
const two = n => String(n).padStart(2, '0'), stamp = d => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}T${two(d.getHours())}:${two(d.getMinutes())}`;
const morning = () => { const d = new Date(); d.setDate(d.getDate() + 1); d.setHours(9, 0); return stamp(d); };
// {words, due} or null; "no reminder" gives due ''
const ask = (words, due) => new Promise(y => {
  const d = $('ask'); $('words').hidden = words === null; $('words').value = ''; $('due').value = due || morning(); d.returnValue = '';
  d.onclose = () => y(d.returnValue && (words === null || $('words').value.trim()) ? { words: $('words').value.trim(), due: d.returnValue === 'ok' ? $('due').value : '' } : null);
  d.showModal();
});
async function tasks() {
  let v;
  try { const r = await fetch('tasks?q=' + enc($('q').value)); if (!r.ok) throw 0; v = await r.json(); } catch { $('rows').textContent = say.offline; return; }
  if (!ofTasks) return;
  if (!v.length) { $('rows').textContent = say.none; return; }
  $('rows').replaceChildren(...v.map(t => {
    const mk = (n, s) => { const e = document.createElement(n); e.textContent = s || ''; return e; };
    const act = async q => { try { const r = await post('task?n=' + enc(t.n) + '&k=' + t.k + '&t=' + enc(t.t) + '&' + q); if (!r.ok) throw 0; } catch { alert(say.failed); } tasks(); };
    const d = mk('div'), box = mk('button', t.d ? '☑' : '☐'), mid = mk('div'), bell = mk('button', '⏰'), del = mk('button', '✕');
    d.className = 'task' + (t.d ? ' done' : '') + (t.late ? ' late' : '');
    mid.append(mk('b', t.t), mk('span', (t.w ? t.w + '  ' : '') + t.n));
    box.onclick = () => act('op=' + (t.d ? 'open' : 'done'));
    bell.onclick = async () => { const a = await ask(null, t.due); if (a) act('op=due&due=' + a.due); };
    del.onclick = () => { if (confirm(say.dropt)) act('op=drop'); };
    mid.onclick = () => open(t.n);
    d.append(box, mid, bell, del); return d;
  }));
}
const tab = on => { ofTasks = on; $('tt').classList.toggle('on', on); $('tn').classList.toggle('on', !on); list(); };
async function list() {
  if (ofTasks) return tasks();
  let rows;
  try { const r = await fetch('list?q=' + enc($('q').value)); if (!r.ok) throw 0; rows = await r.json(); } catch { $('rows').textContent = say.offline; return; }
  if (ofTasks) return;
  $('rows').replaceChildren(...rows.map(m => {
    const d = document.createElement('div'), b = document.createElement('b'), s = document.createElement('span');
    b.textContent = m.n; s.textContent = new Date(m.t).toLocaleString([], { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' }) + '  ' + m.s;
    d.append(b, s); d.onclick = () => open(m.n); return d;
  }));
}
const pics = () => { for (const i of doc.querySelectorAll('img')) { const s = i.getAttribute('src'); if (/^i\/\w+$/.test(s)) i.src = s + '?n=' + enc(name); } };
async function open(n) {
  let h = '<p><br></p>', v = '0';
  if (n) { try { const r = await fetch('note?n=' + enc(n)); if (!r.ok) throw 0; const j = await r.json(); h = j.h || h; v = j.v; } catch { $('state').textContent = say.offline; return list(); } }
  name = n; ver = v; dirty = false; gen++;
  doc.innerHTML = h; pics(); // built by the server from the note's own parts: no markup of anybody else gets here
  $('home').hidden = true; $('edit').hidden = false; $('state').textContent = ''; scrollTo(0, 0);
  if (!history.state) history.pushState(1, '');
  if (!n) doc.focus();
}
async function save(tidy) {
  clearTimeout(timer);
  if (busy) { await busy; }
  if (!dirty) return true;
  dirty = false; $('state').textContent = say.saving;
  let ok = false;
  busy = (async () => {
    try {
      const r = await post('save?n=' + enc(name) + '&v=' + ver + (tidy === true ? '&tidy=1' : ''), doc.innerHTML);
      if (!r.ok) throw 0;
      const j = await r.json();
      name = j.n; ver = j.v; ok = true;
      if (j.h !== undefined && !dirty) { doc.innerHTML = j.h || '<p><br></p>'; pics(); }
      const im = doc.querySelectorAll('img'); // pictures just sent: from now on by name
      if (im.length === j.i.length) im.forEach((e, k) => { if (e.src.startsWith('data:') && j.n) e.setAttribute('src', 'i/' + j.i[k] + '?n=' + enc(name)); });
      $('state').textContent = j.c ? say.clash : say.saved;
    } catch { dirty = true; $('state').textContent = say.failed; timer = setTimeout(save, 5000); }
  })();
  await busy; busy = null;
  return ok;
}
const touched = () => { dirty = true; clearTimeout(timer); timer = setTimeout(save, 1500); };
async function home() {
  if (!await save()) { history.pushState(1, ''); return; } // the text stays on the screen until it is on the computer
  $('edit').hidden = true; $('home').hidden = false; list();
}
async function picture(f) {
  const u = URL.createObjectURL(f), i = new Image();
  await new Promise((y, n) => { i.onload = y; i.onerror = n; i.src = u; });
  const k = Math.min(1, 1600 / Math.max(i.naturalWidth, i.naturalHeight)), c = document.createElement('canvas');
  c.width = Math.round(i.naturalWidth * k); c.height = Math.round(i.naturalHeight * k);
  const x = c.getContext('2d'); x.fillStyle = '#fff'; x.fillRect(0, 0, c.width, c.height); x.drawImage(i, 0, 0, c.width, c.height);
  URL.revokeObjectURL(u);
  const w = Math.min(640, c.width), d = c.toDataURL('image/jpeg', .85);
  document.execCommand('insertHTML', false, `<img src="${d}" width="${w}" height="${Math.round(w * c.height / c.width)}">`);
}
const pictures = async fs => { doc.focus(); for (const f of fs) { try { await picture(f); } catch { } } touched(); };

document.execCommand('defaultParagraphSeparator', false, 'p');
doc.addEventListener('input', touched);
doc.addEventListener('paste', e => {
  e.preventDefault();
  const f = [...e.clipboardData.files].filter(f => f.type.startsWith('image/'));
  if (f.length) pictures(f); else document.execCommand('insertText', false, e.clipboardData.getData('text/plain'));
});
doc.addEventListener('click', e => {
  const a = e.target.closest('a');
  if (a && getSelection().isCollapsed) { e.preventDefault(); window.open(a.href, '_blank', 'noopener'); return; }
  // a tap on ☐ or ☑ turns it
  const s = getSelection(), n = s.anchorNode;
  if (!s.isCollapsed || !n || n.nodeType !== 3) return;
  for (const k of [s.anchorOffset, s.anchorOffset - 1]) {
    const c = n.data[k]; if (c !== '☐' && c !== '☑') continue;
    const r = document.createRange(); r.setStart(n, k); r.setEnd(n, k + 1);
    const b = r.getBoundingClientRect(); if (e.clientX < b.left - 6 || e.clientX > b.right + 6) continue;
    n.replaceData(k, 1, c === '☐' ? '☑' : '☐'); touched(); return;
  }
});
$('bar').addEventListener('mousedown', e => e.preventDefault()); // the text keeps its selection
$('bar').addEventListener('click', e => {
  const c = e.target.closest('button')?.dataset.c;
  if (!c) return;
  if (c === 'pic') return $('file').click();
  if (c === 'due') return due();
  if (c === 'tidy') { dirty = true; return save(true); }
  doc.focus();
  if (c === 'h2') document.execCommand('formatBlock', false, document.queryCommandValue('formatBlock').toLowerCase() === 'h2' ? 'p' : 'h2');
  else if (c === 'table') { // after the line of the caret, never inside a list or another table
    let n = getSelection().anchorNode; while (n && n.parentNode !== doc) n = n.parentNode;
    const t = document.createElement('table'), p = document.createElement('p'); p.innerHTML = '<br>';
    t.innerHTML = ('<tr>' + '<td><br></td>'.repeat(3) + '</tr>').repeat(3);
    if (n) n.after(t, p); else doc.append(t, p);
    getSelection().collapse(t.rows[0].cells[0], 0);
  }
  else if (c === 'check') document.execCommand('insertText', false, '☐ ');
  else document.execCommand(c);
  touched();
});
// the line of the caret: it becomes a task with this reminder
async function due() {
  let n = getSelection().anchorNode;
  while (n && n.parentNode !== doc) n = n.parentNode;
  if (!n || n.nodeType !== 1 || !/^(P|DIV)$/.test(n.tagName) || !n.textContent.trim()) {
    const a = await ask('', ''); if (!a) return;
    const p = document.createElement('p'); p.textContent = '☐ ' + a.words + (a.due ? ' ⏰' + a.due.replace('T', ' ') : '');
    if (n && n.nodeType === 1 && !n.textContent.trim() && !n.querySelector('img')) n.replaceWith(p); else doc.append(p);
    return touched();
  }
  const mark = / ?⏰\s*\d{4}-\d\d-\d\d[ T]\d\d:\d\d/, old = n.textContent.match(/⏰\s*(\d{4}-\d\d-\d\d)[ T](\d\d:\d\d)/);
  const a = await ask(null, old ? old[1] + 'T' + old[2] : ''); if (!a) return;
  const w = document.createTreeWalker(n, 4); let t;
  while ((t = w.nextNode())) t.data = t.data.replace(mark, '');
  if (!/^[☐☑]/.test(n.textContent)) n.insertBefore(document.createTextNode('☐ '), n.firstChild);
  if (a.due) n.append(' ⏰' + a.due.replace('T', ' '));
  touched();
}
const cellNow = () => { const n = getSelection().anchorNode, c = (n?.nodeType === 1 ? n : n?.parentNode)?.closest?.('td'); return c && doc.contains(c) ? c : null; };
document.addEventListener('selectionchange', () => { if (!$('edit').hidden) $('grid').hidden = !cellNow(); });
$('grid').addEventListener('mousedown', e => e.preventDefault());
$('grid').addEventListener('click', e => {
  const g = e.target.closest('button')?.dataset.g, c = cellNow(); if (!g || !c) return;
  const r = c.parentNode, t = r.closest('table'), k = c.cellIndex, blank = () => { const d = document.createElement('td'); d.innerHTML = '<br>'; return d; };
  if (g === 'r+') { const x = document.createElement('tr'); for (const _ of r.cells) x.append(blank()); r.after(x); }
  else if (g === 'c+') for (const x of [...t.rows]) x.cells[k] ? x.cells[k].after(blank()) : x.append(blank());
  else if (g === 'r-') r.remove();
  else for (const x of [...t.rows]) { x.cells[k]?.remove(); if (!x.cells.length) x.remove(); }
  if (!t.rows.length) t.remove();
  $('grid').hidden = !cellNow(); touched();
});
$('tn').onclick = () => tab(false); $('tt').onclick = () => tab(true);
$('file').onchange = async e => { await pictures([...e.target.files]); e.target.value = ''; };
$('add').onclick = async () => {
  if (!ofTasks) return open('');
  const a = await ask('', ''); if (!a) return;
  try { const r = await post('newtask?due=' + a.due, a.words); if (!r.ok) throw 0; } catch { alert(say.failed); }
  tasks();
};
$('back').onclick = () => history.back();
$('del').onclick = async () => { if (!confirm(say.remove)) return; clearTimeout(timer); if (busy) await busy; dirty = false; if (name) await post('delete?n=' + enc(name)); history.back(); };
$('q').oninput = () => { clearTimeout(timer); timer = setTimeout(list, 250); };
addEventListener('popstate', home);
document.addEventListener('visibilitychange', () => { if (document.hidden) save(); else if (!$('home').hidden) list(); });
addEventListener('beforeunload', e => { if (dirty) e.preventDefault(); });
if (history.state) history.replaceState(null, '');
list();
