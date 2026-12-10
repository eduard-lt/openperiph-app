// Generic SettingKind renderer. One function per kind; nothing here knows a
// vendor. This is the contract Phase 4 rebuilds as Slint components.

let uid = 0;
const nextId = (p) => `${p}-${++uid}`;
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

function kindOf(s) {
  if (s.kind === 'Info' || s.kind === 'Toggle') return s.kind;
  return Object.keys(s.kind)[0];
}

// Choice picks its presentation: segmented for ≤ 4 short options, menu otherwise.
function choiceIsSegmented(opts) {
  return opts.length <= 4 && opts.every((o) => o.length <= 10);
}

function labelBlock(s, lid) {
  const desc = s.description ? `<span class="desc">${esc(s.description)}</span>` : '';
  return `<div class="label"><span id="${lid}">${esc(s.label)}</span>${desc}</div>`;
}

function renderRange(s, lid) {
  const { min, max, step } = s.kind.Range;
  const p = ((s.value - min) / (max - min)) * 100;
  const unit = s.unit ? `<span class="unit">${esc(s.unit)}</span>` : '';
  const stops = (max - min) / step;
  const ticks = stops <= 10 ? `<div class="ticks" aria-hidden="true">${'<i></i>'.repeat(stops + 1)}</div>` : '';
  const fmt = (v) => (max >= 1000 ? Number(v).toLocaleString('en-US') : v);
  const vt = (v) => `${v}${s.unit ? (s.unit === '%' ? ' %' : ' ' + s.unit) : ''}`;
  return `<div class="row stack" data-kind="Range">
    <div class="head">${labelBlock(s, lid)}
      <div class="control"><label class="numfield${max >= 10000 ? ' wide' : ''}">
        <input class="num" type="text" inputmode="numeric" value="${s.value}" aria-label="${esc(s.label)} value${s.unit ? ' in ' + esc(s.unit) : ''}"
          data-min="${min}" data-max="${max}" data-step="${step}">${unit}</label></div>
    </div>
    <div class="range"><div class="slider-col">
      <input type="range" min="${min}" max="${max}" step="${step}" value="${s.value}" style="--p:${p}%"
        aria-labelledby="${lid}" aria-valuetext="${vt(s.value)}" data-unit="${esc(s.unit || '')}">
      ${ticks}
      <div class="bounds num" aria-hidden="true"><span>${fmt(min)}</span><span>${fmt(max)}</span></div>
    </div></div>
  </div>`;
}

function renderToggle(s, lid) {
  return `<div class="row" data-kind="Toggle">${labelBlock(s, lid)}
    <div class="control switch-wrap"><span class="state" aria-hidden="true">${s.value ? 'On' : 'Off'}</span>
      <button class="switch" role="switch" aria-checked="${!!s.value}" aria-labelledby="${lid}"></button></div>
  </div>`;
}

function renderChoice(s, lid) {
  const opts = s.kind.Choice;
  let ctl;
  if (choiceIsSegmented(opts)) {
    ctl = `<div class="segmented" role="radiogroup" aria-labelledby="${lid}">${opts
      .map((o, i) => `<button role="radio" aria-checked="${o === s.value}" tabindex="${o === s.value || (s.value == null && i === 0) ? 0 : -1}">${esc(o)}</button>`)
      .join('')}</div>`;
  } else {
    ctl = `<span class="select"><select aria-labelledby="${lid}">${opts
      .map((o) => `<option${o === s.value ? ' selected' : ''}>${esc(o)}</option>`).join('')}</select>${icon('chevronDown')}</span>`;
  }
  return `<div class="row" data-kind="Choice">${labelBlock(s, lid)}<div class="control">${ctl}</div></div>`;
}

function renderInfo(s, lid) {
  const copy = s.copy
    ? `<button class="btn subtle icon-btn" aria-label="Copy ${esc(s.label)}" title="Copy" data-copy="${esc(s.value)}">${icon('copy')}</button>`
    : '';
  const v = s.mono ? `<code class="v">${esc(s.value)}</code>` : `<span class="v">${esc(s.value)}</span>`;
  return `<div class="row" data-kind="Info">${labelBlock(s, lid)}
    <div class="control info-value" aria-labelledby="${lid}">${v}${copy}</div></div>`;
}

function renderColor(s, lid) {
  return `<div class="row" data-kind="Color">${labelBlock(s, lid)}<div class="control" style="position:relative">
    <button class="swatch-btn" aria-haspopup="dialog" aria-expanded="false" aria-labelledby="${lid}"
      aria-description="Current colour ${esc(s.value)}" data-color>
      <span class="sw${s.mixed ? ' mixed' : ''}" style="background:${s.mixed ? 'transparent' : esc(s.value)}"></span><span class="hex num">${esc(s.value)}</span>${icon('chevronDown')}</button>
  </div></div>`;
}

const RENDERERS = { Range: renderRange, Toggle: renderToggle, Choice: renderChoice, Info: renderInfo, Color: renderColor };

function renderSetting(s) {
  return RENDERERS[kindOf(s)](s, nextId('lbl'));
}

// The Profile group (DESIGN.md › Profiles): the active profile is a normal
// Choice row; the row under it manages profiles and turns into a name field
// (new, rename) or a confirmation (delete) in place.
function renderProfiles(d, mode = '', opts = {}) {
  const p = d.profiles;
  const word = d.kind.toLowerCase();
  const choice = renderSetting({ id: 'profile', label: 'Active profile', kind: { Choice: p.names }, value: p.active,
    description: `Changes are saved to it and put back when the ${word} reconnects` });
  let actions;
  if (mode === 'new' || mode === 'rename' || mode === 'error') {
    const renaming = mode === 'rename';
    const value = renaming ? p.active : mode === 'error' ? 'work' : '';
    const err = mode === 'error'
      ? `<p class="err" role="alert">${icon('alertCircle')}There’s already a profile called “Work”.</p>` : '';
    actions = `<div class="row profile-actions">
      <input class="textfield" type="text" value="${esc(value)}" placeholder="Profile name" maxlength="32"
        aria-label="${renaming ? `New name for ${esc(p.active)}` : 'Name of the new profile'}"${mode === 'error' ? ' aria-invalid="true"' : ''} autofocus>
      <button class="btn primary">${renaming ? 'Rename' : 'Create'}</button><button class="btn subtle">Cancel</button>${err}</div>`;
  } else if (mode === 'delete') {
    const next = p.names.find((n) => n !== p.active);
    actions = `<div class="row profile-actions" role="group" aria-labelledby="del-q">
      <span class="ask"><strong id="del-q">Delete “${esc(p.active)}”?</strong>
        <span>Its saved settings are removed and the ${word} switches to “${esc(next)}”.</span></span>
      <button class="btn" autofocus>Cancel</button><button class="btn danger">${icon('trash')} Delete</button></div>`;
  } else if (p.names.length < 2) {
    // Nothing to choose between or delete yet: one row.
    const hid = nextId('sec');
    return `<section class="section" aria-labelledby="${hid}"><h2 id="${hid}">Profile</h2>
      <div class="group${opts.disabled ? ' disabled-group' : ''}"><div class="row"><div class="label"><span>Profile: ${esc(p.active)}</span>
        <span class="desc">Changes are saved to it and put back when the ${word} reconnects</span></div>
        <div class="control"><button class="btn subtle">${icon('plus')} New profile</button>
        <button class="btn subtle icon-btn" aria-label="Rename ${esc(p.active)}" title="Rename ${esc(p.active)}">${icon('pencil')}</button></div></div></div></section>`;
  } else {
    const one = false;
    actions = `<div class="row profile-actions">
      <button class="btn subtle">${icon('plus')} New profile</button>
      <button class="btn subtle">${icon('pencil')} Rename</button>
      <button class="btn subtle danger"${one ? ' disabled title="A device always keeps one profile"' : ''}>${icon('trash')} Delete</button></div>`;
  }
  const hid = nextId('sec');
  return `<section class="section" aria-labelledby="${hid}"><h2 id="${hid}">Profile</h2>
    <div class="group${opts.disabled ? ' disabled-group' : ''}">${choice}${actions}</div></section>`;
}

// Lighting (DESIGN.md › Lighting): with two or more zones (sections holding
// settings with a lighting role), "All zones" rows on top write to every
// zone; the zones' own rows sit under "Customise each zone", open from the
// start when the zones differ. `settings` are the shown ones.
const short = (n) => n.replace(/ lighting$/i, '');
function allZones(zones) {
  const rows = [];
  const of = (role) => zones.flatMap((z) => z.items.filter((s) => s.lighting === role));
  const same = (list) => list.every((s) => s.value === list[0].value);
  const eff = of('effect');
  if (eff.length) {
    const opts = eff.map((s) => s.kind.Choice).reduce((a, b) => a.filter((o) => b.includes(o)));
    const mixed = !same(eff);
    rows.push({ mixed, label: 'Effect', kind: { Choice: opts }, value: mixed ? null : eff[0].value });
  }
  const col = of('color');
  if (col.length) {
    const mixed = !same(col);
    rows.push({ mixed, label: 'Colour', kind: { Color: {} }, value: mixed ? 'Mixed' : col[0].value });
  }
  const br = of('brightness');
  if (br.length) rows.push({ mixed: !same(br), label: 'Brightness', kind: br[0].kind, value: br[0].value, unit: br[0].unit });
  return rows.map((r) => ({ ...r, description: r.mixed ? 'Mixed: the zones differ' : 'All zones' }));
}

function renderLighting(zones, opts) {
  const rows = allZones(zones);
  const open = rows.some((r) => r.mixed);
  const hid = nextId('sec');
  const pid = nextId('zones');
  const names = zones.map((z, i) => (i ? short(z.name).toLowerCase() : short(z.name))).join(', ');
  const dis = opts.disabled ? ' disabled-group' : '';
  return `<section class="section" aria-labelledby="${hid}"><h2 id="${hid}">Lighting</h2>
    <div class="group${dis}">${rows.map(renderSetting).join('')}</div>
    <div class="disclosure"><button class="btn subtle" aria-expanded="${open}" aria-controls="${pid}" data-disclose>
      ${icon(open ? 'chevronDown' : 'chevronRight')} Customise each zone</button><span class="desc"${open ? ' hidden' : ''}>${esc(names)}</span></div>
    <div class="zones" id="${pid}"${open ? '' : ' hidden'}>${zones.map((z) => {
      const zid = nextId('zone');
      return `<div class="zone" role="group" aria-labelledby="${zid}"><h3 id="${zid}">${esc(short(z.name))}</h3>
        <div class="group${dis}">${z.items.map(renderSetting).join('')}</div></div>`;
    }).join('')}</div></section>`;
}

// Group settings by `section`, keep module order.
function renderSections(settings, opts = {}) {
  const sections = [];
  for (const s of settings) {
    let sec = sections.find((x) => x.name === s.section);
    if (!sec) sections.push((sec = { name: s.section, items: [] }));
    sec.items.push(s);
  }
  const zones = sections.filter((sec) => sec.items.some((s) => s.lighting));
  return sections
    .map((sec) => {
      if (zones.length > 1 && zones.includes(sec)) return sec === zones[0] ? renderLighting(zones, opts) : '';
      const hid = nextId('sec');
      const foot = opts.foot && opts.foot[sec.name] ? `<p class="foot">${icon('info')}<span>${opts.foot[sec.name]}</span></p>` : '';
      return `<section class="section" aria-labelledby="${hid}"><h2 id="${hid}">${esc(sec.name)}</h2>
        <div class="group${opts.disabled ? ' disabled-group' : ''}">${sec.items.map(renderSetting).join('')}</div>${foot}</section>`;
    })
    .join('');
}

// A segmented Choice only stays segmented while it fits its row at the
// current text size; otherwise it becomes a menu (same component, same value).
function fitChoices(root) {
  root.querySelectorAll('.segmented').forEach((g) => {
    const row = g.closest('.row');
    if (!row || g.scrollWidth <= row.clientWidth - 32) return;
    const items = [...g.querySelectorAll('[role="radio"]')];
    const sel = document.createElement('span');
    sel.className = 'select';
    sel.innerHTML = `<select aria-labelledby="${g.getAttribute('aria-labelledby')}">${items.map((b) =>
      `<option${b.getAttribute('aria-checked') === 'true' ? ' selected' : ''}>${b.textContent}</option>`).join('')}</select>${icon('chevronDown')}`;
    g.replaceWith(sel);
  });
}

// Wire up behaviour for everything rendered inside `root`.
function wire(root) {
  fitChoices(root);
  root.querySelectorAll('input[type="range"]').forEach((r) => {
    const row = r.closest('.row');
    const num = row.querySelector('.numfield input');
    const unit = r.dataset.unit;
    const sync = (v) => {
      const p = ((v - r.min) / (r.max - r.min)) * 100;
      r.style.setProperty('--p', p + '%');
      r.setAttribute('aria-valuetext', `${v}${unit ? (unit === '%' ? ' %' : ' ' + unit) : ''}`);
    };
    r.addEventListener('input', () => { num.value = r.value; sync(r.value); });
    num.addEventListener('change', () => {
      const st = +num.dataset.step;
      let v = Math.round(+num.value / st) * st;
      v = Math.min(+num.dataset.max, Math.max(+num.dataset.min, isNaN(v) ? +r.value : v));
      num.value = v; r.value = v; sync(v);
    });
    num.addEventListener('keydown', (e) => {
      if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
      e.preventDefault();
      const st = +num.dataset.step * (e.shiftKey ? 10 : 1);
      const v = Math.min(+num.dataset.max, Math.max(+num.dataset.min, +num.value + (e.key === 'ArrowUp' ? st : -st)));
      num.value = v; r.value = v; sync(v);
    });
  });
  root.querySelectorAll('.switch').forEach((sw) => sw.addEventListener('click', () => {
    const on = sw.getAttribute('aria-checked') !== 'true';
    sw.setAttribute('aria-checked', on);
    const st = sw.parentElement.querySelector('.state');
    if (st) st.textContent = on ? 'On' : 'Off';
  }));
  root.querySelectorAll('[role="radiogroup"]').forEach((g) => {
    const items = [...g.querySelectorAll('[role="radio"]')];
    const pick = (b, focus) => {
      items.forEach((x) => { x.setAttribute('aria-checked', x === b); x.tabIndex = x === b ? 0 : -1; });
      if (focus) b.focus();
    };
    items.forEach((b, i) => {
      b.addEventListener('click', () => pick(b));
      b.addEventListener('keydown', (e) => {
        const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
        if (!d) return;
        e.preventDefault();
        pick(items[(i + d + items.length) % items.length], true);
      });
    });
  });
  root.querySelectorAll('[data-disclose]').forEach((b) => b.addEventListener('click', () => {
    const open = b.getAttribute('aria-expanded') !== 'true';
    b.setAttribute('aria-expanded', open);
    b.innerHTML = `${icon(open ? 'chevronDown' : 'chevronRight')} Customise each zone`;
    document.getElementById(b.getAttribute('aria-controls')).hidden = !open;
    b.nextElementSibling.hidden = open;
  }));
  root.querySelectorAll('[data-copy]').forEach((b) => b.addEventListener('click', () => {
    navigator.clipboard?.writeText(b.dataset.copy);
    b.innerHTML = icon('check');
    b.setAttribute('aria-label', 'Copied');
    setTimeout(() => { b.innerHTML = icon('copy'); }, 1500);
  }));
  root.querySelectorAll('[role="tablist"]').forEach((tl) => {
    const tabs = [...tl.querySelectorAll('[role="tab"]')];
    const show = (t, focus) => {
      tabs.forEach((x) => {
        const on = x === t;
        x.setAttribute('aria-selected', on); x.tabIndex = on ? 0 : -1;
        document.getElementById(x.getAttribute('aria-controls')).hidden = !on;
      });
      if (focus) t.focus();
    };
    tabs.forEach((t, i) => {
      t.addEventListener('click', () => show(t));
      t.addEventListener('keydown', (e) => {
        const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
        if (d) { e.preventDefault(); show(tabs[(i + d + tabs.length) % tabs.length], true); }
      });
    });
  });
}
