// Phase 8 (DESIGN.md › Keymaps and macros): a VIA keyboard, its Keymap and
// Macros pages. Loaded by app.html after render.js. Sample data only: the
// layout is a generic 75 % board, the keycodes QMK's.

// One layout row: [label, width] or a number (gap in key units).
const QK75_ROWS = [
  [['Esc'], 0.25, ['F1'], ['F2'], ['F3'], ['F4'], 0.25, ['F5'], ['F6'], ['F7'], ['F8'], 0.25, ['F9'], ['F10'], ['F11'], ['F12'], 0.25, ['Del']],
  [['`'], ['1'], ['2'], ['3'], ['4'], ['5'], ['6'], ['7'], ['8'], ['9'], ['0'], ['-'], ['='], ['Bksp', 2], 0.25, ['Home']],
  [['Tab', 1.5], ['Q'], ['W'], ['E'], ['R'], ['T'], ['Y'], ['U'], ['I'], ['O'], ['P'], ['['], [']'], ['\\', 1.5], 0.25, ['PgUp']],
  [['Caps', 1.75], ['A'], ['S'], ['D'], ['F'], ['G'], ['H'], ['J'], ['K'], ['L'], [';'], ["'"], ['Enter', 2.25], 0.25, ['PgDn']],
  [['Shift', 2.25], ['Z'], ['X'], ['C'], ['V'], ['B'], ['N'], ['M'], [','], ['.'], ['/'], ['Shift', 1.75], 0.25, ['↑'], 0.25, ['End']],
  [['Ctrl', 1.25], ['Win', 1.25], ['Alt', 1.25], ['Space', 6.25], ['Alt'], ['Fn'], ['Ctrl'], 0.25, ['←'], ['↓'], ['→']],
];

// Keys whose code differs per layer (layer → { label on layer 0: label }).
const QK75_LAYERS = [
  { Caps: 'Ctrl', Fn: 'MO(1)' },
  { F1: 'Bri −', F2: 'Bri +', F3: 'Effect', F5: 'Mute', F6: 'Vol −', F7: 'Vol +', F9: 'Prev', F10: 'Play', F11: 'Next', Caps: 'Caps', Fn: 'MO(1)', Del: 'M0' },
  { Fn: 'MO(1)' },
  { Fn: 'MO(1)' },
];
// Changed since the original backup: shown with a dot.
const QK75_CHANGED = { 0: ['Caps'], 1: ['Del'] };

function qk75Keys(layer) {
  const keys = [];
  let y = 0;
  for (const row of QK75_ROWS) {
    let x = 0;
    for (const k of row) {
      if (typeof k === 'number') { x += k; continue; }
      const [label, w = 1] = k;
      const overrides = QK75_LAYERS[layer];
      let shown = overrides[label] ?? (layer === 0 ? label : '▽');
      keys.push({ x, y: y + (y >= 1 ? 0.25 : 0), w, base: label, label: shown,
        transparent: shown === '▽', changed: (QK75_CHANGED[layer] || []).includes(label) });
      x += w;
    }
    y += 1;
  }
  return keys;
}

// Replaces data.js's Info-only entry: the same board once it has a definition.
Object.assign(DEVICES.find((x) => x.slug === 'qk75'), {
  profiles: { active: 'Default', names: ['Default'] },
  definition: { name: 'QwertyKey75', source: 'from file qk75.json, 3 Dec' },
  settings: [
    { id: 'keymap', label: 'Keymap', section: 'Keys', kind: { Keymap: { layers: 4 } }, value: null },
    { id: 'macros', label: 'Macros', section: 'Keys', kind: { Macro: { count: 16, bytes: 1024 } }, value: { used: 3, bytes: 142 } },
    { id: 'ch3_1', label: 'Brightness', section: 'Backlight', lighting: 'brightness', kind: { Range: { min: 0, max: 9, step: 1 } }, value: 6 },
    { id: 'ch3_2', label: 'Effect', section: 'Backlight', lighting: 'effect', kind: { Choice: ['Off', 'Static', 'Breathing', 'Wave', 'Spectrum', 'Reactive', 'Rain'] }, value: 'Wave' },
    { id: 'ch3_3', label: 'Speed', section: 'Backlight', kind: { Range: { min: 0, max: 4, step: 1 } }, value: 2,
      shownWhen: { setting: 'ch3_2', values: ['Breathing', 'Wave', 'Spectrum', 'Reactive', 'Rain'] } },
    { id: 'ch3_4', label: 'Colour', section: 'Backlight', lighting: 'color', kind: { Color: {} }, value: '#FF8A00',
      shownWhen: { setting: 'ch3_2', values: ['Static', 'Breathing', 'Reactive'] } },
    { id: 'protocol', label: 'VIA protocol', section: 'Keyboard', kind: 'Info', value: '11' },
  ],
});

// --- Device page rows for the two new kinds -------------------------------

// KeymapRow and MacroRow: a summary and a button that opens the editor page.
function renderKeymapRow(s, lid) {
  return `<div class="row" data-kind="Keymap">${labelBlock({ ...s, description: `${s.kind.Keymap.layers} layers · changes are saved on the keyboard` }, lid)}
    <div class="control"><a class="btn" href="#keymap/qk75" aria-describedby="${lid}">Edit keymap ${icon('chevronRight')}</a></div></div>`;
}
function renderMacroRow(s, lid) {
  const m = s.kind.Macro;
  return `<div class="row" data-kind="Macro">${labelBlock({ ...s, description: `${s.value.used} of ${m.count} used · ${s.value.bytes} of ${m.bytes} bytes` }, lid)}
    <div class="control"><a class="btn" href="#macros/qk75" aria-describedby="${lid}">Edit macros ${icon('chevronRight')}</a></div></div>`;
}
RENDERERS.Keymap = renderKeymapRow;
RENDERERS.Macro = renderMacroRow;

// The banner a VIA keyboard shows until it has a definition.
function definitionBanner(v) {
  const notFound = v === 'nodef-404';
  return `<div class="banner info" role="status">${icon('keyboard')}<div class="text">
    <strong>OpenPeriph needs this keyboard’s VIA definition</strong>
    <p>${notFound
      ? 'This keyboard isn’t in the VIA library. Load its definition from a file: the maker usually provides one (often called <code>via.json</code>).'
      : 'The definition describes its keys and lighting. Load the file from the keyboard’s maker, or download it from the VIA library.'}</p>
    <div class="actions"><button class="btn primary">${icon('file')} Load from file…</button>
    ${notFound ? '' : `<button class="btn subtle">${icon('download')} Download</button>`}</div></div></div>`;
}

function definitionRow(d) {
  return `<div class="row"><div class="label"><span>Keyboard definition</span>
    <span class="desc">${d.definition ? `${esc(d.definition.name)} · ${esc(d.definition.source)}` : 'None loaded'}</span></div>
    <div class="control"><button class="btn subtle">${icon('file')} Change…</button>${d.definition ? `<button class="btn subtle danger">Remove</button>` : ''}</div></div>`;
}

// --- Keymap page ----------------------------------------------------------

const PICKER = {
  Basic: ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z',
    '1', '2', '3', '4', '5', '6', '7', '8', '9', '0', 'Enter', 'Esc', 'Bksp', 'Tab', 'Space', '-', '=', '[', ']', '\\', ';', "'", '`', ',', '.', '/',
    'Caps', 'F1', 'F2', 'F3', 'F4', 'F5', 'F6', 'F7', 'F8', 'F9', 'F10', 'F11', 'F12', 'PrtSc', 'ScrLk', 'Pause', 'Ins', 'Home', 'PgUp', 'Del', 'End', 'PgDn', '→', '←', '↓', '↑', 'None', '▽ Transparent'],
  Modifiers: ['Ctrl', 'Shift', 'Alt', 'Win', 'Right Ctrl', 'Right Shift', 'Right Alt', 'Right Win', 'Ctrl + key…', 'Shift + key…', 'Mod-tap…', 'One-shot mod…'],
  Media: ['Mute', 'Vol +', 'Vol −', 'Play', 'Next', 'Prev', 'Stop', 'Calc', 'Mail', 'My PC', 'Bri +', 'Bri −', 'Sleep', 'Wake', 'Mouse ↑', 'Mouse ↓', 'Click 1', 'Click 2'],
  Layers: ['MO(n)', 'TG(n)', 'TO(n)', 'OSL(n)', 'TT(n)', 'DF(n)', 'LT(n, key)', 'LM(n, mod)'],
  Lighting: ['Toggle', 'Next effect', 'Prev effect', 'Hue +', 'Hue −', 'Sat +', 'Sat −', 'Bri +', 'Bri −', 'Speed +', 'Speed −'],
  Macros: Array.from({ length: 16 }, (_, i) => `M${i}`),
  Keyboard: ['Effect', 'Speed', 'Win lock', 'Swap ⌥/⌘', 'Battery', 'BT 1', 'BT 2', 'BT 3', '2.4 GHz', 'USB', 'Factory test'],
  Any: [],
};

// The keyboard scales to its box: positions are fractions of the layout.
function keyboardSvgFree(layer, selected) {
  const keys = qk75Keys(layer);
  const width = Math.max(...keys.map((k) => k.x + k.w));
  const height = Math.max(...keys.map((k) => k.y + 1));
  const pc = (v, of) => `${(v / of) * 100}%`;
  return `<div class="kb" role="grid" aria-label="Layer ${layer} keys" style="aspect-ratio:${width}/${height}">
    ${keys.map((k, i) => `<button class="key${k.transparent ? ' transparent' : ''}${i === selected ? ' sel' : ''}${k.changed ? ' changed' : ''}"
      style="left:${pc(k.x, width)};top:${pc(k.y, height)};width:calc(${pc(k.w, width)} - 3px);height:calc(${pc(1, height)} - 3px)" tabindex="${i === selected ? 0 : -1}"
      aria-label="Layer ${layer}, ${esc(k.base)} key, assigned ${esc(k.transparent ? 'transparent (layer below)' : k.label)}${k.changed ? ', changed' : ''}"
      >${esc(k.label)}</button>`).join('')}</div>`;
}

function pageKeymap(r) {
  const d = DEVICES.find((x) => x.slug === 'qk75');
  const v = r.variant || '';
  const layer = v === 'layer1' || v === 'error' ? 1 : 0;
  const cat = v === 'layers' ? 'Layers' : v === 'any' ? 'Any' : 'Basic';
  const keys = qk75Keys(layer);
  const sel = keys.findIndex((k) => k.base === (layer === 1 ? 'Del' : 'Caps'));
  const s = keys[sel];
  const tabs = Object.keys(PICKER).map((c) => `<button role="tab" aria-selected="${c === cat}" tabindex="${c === cat ? 0 : -1}">${esc(c)}</button>`).join('');
  let grid;
  if (cat === 'Layers') {
    grid = `<div class="ask-layer"><p><strong>MO(n)</strong>: the layer while the key is held.</p>
      <div class="segmented" role="radiogroup" aria-label="Layer">${[0, 1, 2, 3].map((n) => `<button role="radio" aria-checked="${n === 2}" tabindex="${n === 2 ? 0 : -1}">Layer ${n}</button>`).join('')}</div>
      <button class="btn primary">Assign MO(2)</button></div>`;
  } else if (cat === 'Any') {
    grid = `<div class="ask-layer"><input class="textfield" type="text" value="LT(1,KC_SPC)" aria-label="Keycode" style="max-width:none">
      <span class="desc">Space when tapped, layer 1 while held</span><button class="btn primary">Assign</button></div>
      <p class="desc" style="padding:4px 0 0">QMK names (<code>KC_A</code>, <code>LCTL(KC_C)</code>, <code>MT(MOD_LSFT,KC_A)</code>) or a hex code like <code>0x7E00</code>. Keys that restart the keyboard into its bootloader can’t be assigned.</p>`;
  } else {
    grid = `<div class="pick-grid" role="listbox" aria-label="${esc(cat)} keycodes">${PICKER[cat].map((p) =>
      `<button role="option" aria-selected="${p === s.label}" class="pick">${esc(p)}</button>`).join('')}</div>`;
  }
  const status = v === 'error'
    ? `<p class="err" role="alert">${icon('alertCircle')}The keyboard didn’t keep the change to Del on layer 1, so it was put back. The keymap shown is what the keyboard has.</p>`
    : `<p class="saved" role="status">${icon('check')} Saved to the keyboard</p>`;
  let body = `<header class="page-header"><div class="titles">
      <a class="btn subtle back" href="#device/qk75" aria-label="Back to ${esc(d.name)}" title="Back (Esc)">${icon('chevronLeft')} ${esc(d.name)}</a><h1 class="title">Keymap</h1></div>
      <button class="btn subtle" title="Undo (Ctrl+Z)">${icon('undo')} Undo</button>
      <a class="btn" href="#keymap/qk75/backups">${icon('history')} Backups…</a></header>
    <div class="segmented layers" role="radiogroup" aria-label="Layer">${[0, 1, 2, 3].map((n) =>
      `<button role="radio" aria-checked="${n === layer}" tabindex="${n === layer ? 0 : -1}">Layer ${n}</button>`).join('')}</div>
    <div class="group kb-wrap">${keyboardSvgFree(layer, sel)}</div>
    <div class="kb-status"><span><strong>${esc(s.base)}</strong> on layer ${layer} is <strong>${esc(s.label)}</strong></span>${status}</div>
    <section class="section picker" aria-label="Keycodes"><div class="picker-head">
      <label class="search">${icon('search')}<input type="search" placeholder="Search keycodes" aria-label="Search keycodes"></label></div>
      <div class="tabs" role="tablist" aria-label="Keycode categories">${tabs}</div>
      <div class="group" style="padding:12px">${grid}</div></section>`;
  if (v === 'backups') setTimeout(showBackups, 0);
  return body;
}

function showBackups() {
  const d = document.createElement('dialog');
  d.className = 'confirm wide';
  d.setAttribute('aria-labelledby', 'bk-h');
  const rows = [
    ['Original', 'As OpenPeriph first found it · 3 Dec, 21:40', true],
    ['Before editing', 'Today, 22:05', false],
    ['Before editing', 'Today, 21:52', false],
    ['Backup', 'Saved by you · Today, 21:45', false],
  ];
  d.innerHTML = `<div class="d-body"><h2 id="bk-h">Keymap backups</h2>
    <p>OpenPeriph keeps the keymap it first found, and a copy before each editing session (the last 10). Restoring writes back only the keys that differ, and backs up the current keymap first.</p>
    <div class="group">${rows.map(([n, when, orig]) => `<div class="row"><div class="label"><span>${n}</span><span class="desc">${when}</span></div>
      <div class="control"><button class="btn${orig ? '' : ' subtle'}">Restore…</button></div></div>`).join('')}</div></div>
    <div class="d-foot"><button class="btn">${icon('plus')} Back up now</button><button class="btn primary" autofocus>Close</button></div>`;
  document.body.appendChild(d);
  d.querySelectorAll('button').forEach((x) => x.addEventListener('click', () => {
    if (x.textContent.includes('Restore')) return confirmRestore(d);
    d.close(); d.remove();
  }));
  d.addEventListener('cancel', () => d.remove());
  d.showModal();
}

function confirmRestore(parent) {
  const d = document.createElement('dialog');
  d.className = 'confirm';
  d.innerHTML = `<div class="d-body"><h2>Restore the original keymap?</h2>
    <p>12 keys on 2 layers and 1 macro change back. The current keymap is backed up first, so you can return to it.</p></div>
    <div class="d-foot"><button class="btn" autofocus>Cancel</button><button class="btn primary">Restore</button></div>`;
  document.body.appendChild(d);
  d.querySelectorAll('button').forEach((x) => x.addEventListener('click', () => { d.close(); d.remove(); }));
  d.showModal();
}

// --- Macros page ----------------------------------------------------------

function pageMacros(r) {
  const d = DEVICES.find((x) => x.slug === 'qk75');
  const macros = ['Hello{KC_ENT}', '{KC_LCTL,KC_LSFT,KC_ESC}', 'git status{KC_ENT}{100}git diff{KC_ENT}', ...Array(13).fill('')];
  const bad = r.variant === 'error';
  if (bad) macros[3] = '{KC_LCTL,KC_C';
  const rows = macros.map((m, i) => `<div class="row macro"><span class="mslot num">M${i}</span>
    <input class="textfield mono" type="text" value="${esc(m)}" placeholder="Empty" aria-label="Macro M${i}"${bad && i === 3 ? ' aria-invalid="true" aria-describedby="m-err"' : ''}>
    ${bad && i === 3 ? `<p class="err" id="m-err" role="alert">${icon('alertCircle')}A { isn’t closed. Write \\{ for a literal brace.</p>` : ''}</div>`).join('');
  return `<header class="page-header"><div class="titles">
      <a class="btn subtle back" href="#device/qk75" aria-label="Back to ${esc(d.name)}" title="Back (Esc)">${icon('chevronLeft')} ${esc(d.name)}</a><h1 class="title">Macros</h1>
      <span class="sub">A macro types text or presses keys when you press its key (assign M0–M15 in the keymap).</span></div></header>
    <div class="meter-row"><span>142 of 1,024 bytes</span><div class="meter" role="meter" aria-valuemin="0" aria-valuemax="1024" aria-valuenow="142" aria-label="Macro memory used"><i style="width:14%"></i></div></div>
    <div class="group">${rows}</div>
    <p class="foot desc">Text types as is. <code>{KC_F5}</code> taps a key, <code>{KC_LCTL,KC_C}</code> presses keys together, <code>{+KC_LSFT}</code> / <code>{-KC_LSFT}</code> hold and release, <code>{100}</code> waits 100 ms. Each change is saved when you press Enter or leave the field.</p>`;
}

// --- Hook into app.html ----------------------------------------------------

const basePageDevice = pageDevice;
pageDevice = function (r) {
  if (r.slug !== 'qk75') return basePageDevice(r);
  const d = DEVICES.find((x) => x.slug === 'qk75');
  const v = r.variant || '';
  if (v.startsWith('nodef')) {
    const nd = { ...d, definition: null };
    return deviceHeader(nd) + definitionBanner(v) +
      renderSections([{ id: 'rgb', label: 'Brightness', section: 'Backlight', kind: { Range: { min: 0, max: 100, step: 1 } }, value: 60, unit: '%',
        description: 'Without the definition only the standard lighting controls are known' }]) +
      aboutSection(nd).replace('</div></section>', `${definitionRow(nd)}</div></section>`);
  }
  // Keymap and macros live on the keyboard, outside profiles; lighting is in them.
  return deviceHeader(d) + renderProfiles(d) + renderSections(shownSettings(d.settings)) +
    aboutSection(d).replace(/<\/div><\/section>$/, `${definitionRow(d)}</div></section>`);
};
PAGES.keymap = pageKeymap;
PAGES.macros = pageMacros;
