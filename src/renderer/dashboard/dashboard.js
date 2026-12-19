import { nf, tokens, usd, co2, energy, water, pct, ago, shortDate, esc } from '../shared/format.js';
import { gauge, barChart, rangeBar, SHADES } from '../shared/charts.js';
import { providerMark, PROVIDER_LABEL } from '../shared/marks.js';
import { groupByProduct, originLabel, timingLabel, projectionLabel } from '../shared/gauges.js';
import { initI18n, applyStaticI18n, t, intl, lang } from '../shared/i18n.js';

const $ = (s) => document.querySelector(s);

// Les feux de macOS recouvrent la barre ; ailleurs, rien à éviter.
if (/mac/i.test(navigator.platform || '')) document.documentElement.classList.add('mac');

let snap = null;
let days = 30;
let metric = 'tokens'; // grandeur affichée
let grain = 'day'; // granularité : 'day' (série) ou 'hour' (profil)

// ---------------------------------------------------------------------------
// Lecture
// ---------------------------------------------------------------------------

let request = 0;

/**
 * Demande l'instantané de la période choisie. Rend faux si une demande plus
 * récente est partie entre-temps.
 *
 * Les réponses n'arrivent pas toujours dans l'ordre : « Tout » puis « 7 j »
 * cliqués vite peignaient la première réponse lente par-dessus la bonne.
 */
async function load(fetch = () => window.trace.getSnapshot({ days })) {
  const mine = ++request;
  const next = await fetch();
  if (mine !== request) return false;
  snap = next;
  // La première passe de lecture n'est pas finie : le cœur préviendra, mais
  // une annonce émise avant que la page n'écoute serait perdue.
  if (snap.loading) setTimeout(() => { if (snap.loading) load().then((ok) => ok && requestRender()); }, 1500);
  return true;
}

// ---------------------------------------------------------------------------
// Héros
// ---------------------------------------------------------------------------

function trendChip(value, significant, inverse = true) {
  if (value == null || !significant) return '<span class="trend faint">—</span>';
  const up = value > 0;
  // Consommer plus n'est pas une bonne nouvelle : la hausse est signalée en
  // chaud, la baisse en neutre. La couleur ne félicite pas la croissance.
  const cls = up && inverse ? 'c-hot' : 'faint';
  return `<span class="trend num ${cls}">${up ? '▲' : '▼'} ${nf(Math.abs(value), 0)} %</span>`;
}

/**
 * La variation d'un groupe (modèle, projet) contre la période précédente.
 *
 * Même garde-fou que pour les totaux : une période de comparaison presque
 * vide produit des pourcentages absurdes, qu'on remplace par un tiret. Un
 * groupe sans homologue est « nouveau », pas « +∞ % ».
 */
function changeCell(g, total) {
  const v = g.versusPrevious;
  if (!v) return `<td class="num faint">${esc(t('col.new'))}</td>`;
  const significant = v.tokens > Math.max(1000, total * 0.02);
  const title = t('col.changeTitle', { tokens: tokens(v.tokens), cost: usd(v.costUSD) });
  return `<td class="num" title="${esc(title)}">${trendChip(v.tokensChange, significant)}</td>`;
}

function renderHero() {
  renderGauges();
  const waiting = snap.loading && !snap.report.eventCount;
  $('#figures').hidden = waiting;
  if (waiting) return;

  const tot = snap.report.totals;
  const tr = snap.report.trend;
  const c = tot.carbon.gramsCO2e;
  const chip = (v) => (tr.significant && v != null ? trendChip(v, true) : '');

  // Les trois grandeurs mesurées choisissent ce que trace le graphique qui les
  // prolonge ; l'énergie, qui n'a pas de série, reste une simple lecture.
  const fig = (key, label, value, trend, detail) => {
    const inner = `<span class="legend">${esc(label)}</span>
      <span class="v"><span class="num ${key ? `c-${key}` : ''}">${value}</span>${trend}</span>
      <span class="x faint num">${detail}</span>`;
    return key
      ? `<button type="button" class="fig m-${key}" data-metric="${key}" data-keep="seg-${key}" aria-pressed="${metric === key}">${inner}</button>`
      : `<div class="fig">${inner}</div>`;
  };
  // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  $('#figures').innerHTML = [
    fig('tokens', t('hero.tokens'), tokens(tot.tokens.total), chip(tr.tokens), esc(t('hero.requests', { n: nf(tot.requests) }))),
    fig('cost', t('hero.cost'), usd(tot.costUSD), chip(tr.cost), esc(t('hero.cacheSaved', { amount: usd(tot.cacheSavingsUSD) }))),
    fig('carbon', t('hero.carbon'), co2(c.mid), chip(tr.carbon), `${co2(c.min)} – ${co2(c.max)}`),
    fig(null, t('hero.energy'), energy(tot.carbon.energyWh.mid), '', `${energy(tot.carbon.energyWh.min)} – ${energy(tot.carbon.energyWh.max)}`),
  ].join('');
  for (const b of document.querySelectorAll('#figures [data-metric]')) {
    b.onclick = () => { metric = b.dataset.metric; chartActive = null; render(); };
  }
  for (const el of document.querySelectorAll('#figures .trend')) el.title = t('hero.versus');
}

// ---------------------------------------------------------------------------
// Panneaux
// ---------------------------------------------------------------------------

function card(cls, title, aside = '') {
  const s = document.createElement('section');
  s.className = `card panel ${cls}`;
  // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.innerHTML = `<h2>${esc(title)}${aside ? `<span class="aside faint">${aside}</span>` : ''}</h2>`;
  return s;
}

/**
 * Le budget mensuel : où l'on en est, et où cela mène.
 *
 * Il décrit le MOIS EN COURS quelle que soit la période affichée : un plafond
 * mensuel comparé à une vue sur sept jours n'aurait aucun sens.
 */
function budgetCard() {
  const b = snap.budget;
  if (!b) return null;
  const month = new Date(b.monthStart).toLocaleDateString(intl(), { month: 'long', year: 'numeric' });
  const s = card('span-12', t('budget.title'), esc(month));

  const hot = b.state !== 'ok';
  const fill = Math.min(100, b.percent);
  const mark = b.projectedPercent != null ? Math.min(100, b.projectedPercent) : null;
  const verdict = b.state === 'over' ? t('budget.over')
    : b.state === 'projected-over' ? t('budget.projectedOver')
    : b.projectedUSD != null ? t('budget.onTrack') : '';

  // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.insertAdjacentHTML('beforeend', `
    <div class="budget-line">
      <span class="v num ${hot ? 'c-hot' : 'c-cost'}">${usd(b.spentUSD)}</span>
      <span class="faint num">${esc(t('budget.of', { limit: usd(b.limitUSD), percent: nf(b.percent, 0) }))}</span>
      ${verdict ? `<span class="${hot ? 'c-hot' : 'faint'}">${esc(verdict)}</span>` : ''}
    </div>
    <div class="budget-bar" role="img" aria-label="${esc(t('budget.aria', { percent: nf(b.percent, 0) }))}">
      <div class="budget-fill ${hot ? 'hot' : ''}" style="width:${fill}%"></div>
      ${mark != null ? `<div class="budget-mark" style="left:${mark}%" title="${esc(t('budget.projectedTitle', { amount: usd(b.projectedUSD) }))}"></div>` : ''}
    </div>
    <div class="note" style="margin-top:9px">
      ${b.projectedUSD != null
        ? esc(t('budget.projection', { amount: usd(b.projectedUSD), percent: nf(b.projectedPercent, 0) }))
        : esc(t('budget.noProjection'))}
      ${b.costIncomplete ? ` <strong class="c-hot">${esc(t('budget.incomplete'))}</strong>` : ''}
    </div>`);
  return s;
}

/**
 * Les limites, en tête de page : c'est la seule information sur laquelle on
 * peut encore agir dans l'heure. Un bloc par produit, ses fenêtres côte à côte.
 */
function renderGauges() {
  const host = $('#gauges');
  if (snap.loading && !snap.gauges.length) {
    host.replaceChildren();
    return;
  }
  const out = document.createDocumentFragment();

  if (!snap.gauges.length) {
    const none = document.createElement('div');
    none.className = 'note';
    none.textContent = t('gauges.none');
    out.appendChild(none);
  }

  for (const block of groupByProduct(snap.gauges)) {
    const b = document.createElement('section');
    b.className = 'block';
    // Un produit à une seule fenêtre n'a pas besoin d'autant de place.
    b.style.flexGrow = Math.min(3, block.gauges.length);
    // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
    b.innerHTML = `<div class="block-head">
        ${providerMark(block.provider, 14)}
        <h2 class="pname">${esc(block.product)}</h2>
        ${block.origin ? `<span class="origin faint">${esc(block.origin)}</span>` : ''}
      </div><div class="wins"></div>`;

    for (const g of block.gauges) {
      const row = document.createElement('div');
      row.className = 'win';
      row.dataset.gauge = g.id;

      // Sans échelle, ni pourcentage ni barre : une barre vide se lisait
      // « 0 % », soit l'exact contraire de « on ne sait pas ».
      const known = g.percent != null;
      const shown = known
        ? `${g.approximate ? '≈ ' : ''}${pct(g.percent)}`
        : esc(t('gauges.used', { amount: tokens(g.used) }));
      const action = known ? t('gauges.adjust') : t('gauges.define');

      // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
      row.innerHTML = `<div class="win-top">
          <span class="wname">${esc(g.label)}</span>
          <span class="val num ${known ? '' : 'unscaled'} ${g.percent >= 85 ? 'c-hot' : ''}${g.approximate ? ' faint' : ''}">${shown}</span>
        </div>${known ? '<div class="bar"></div><div class="scale faint num" aria-hidden="true"><i>0</i><i>25</i><i>50</i><i>75</i><i>100</i></div>' : ''}
        <div class="win-meta faint"><span>${esc(timingLabel(g))}</span>${
          projectionLabel(g) ? `<span class="proj c-hot">${esc(t('gauge.atThisPace', { label: projectionLabel(g) }))}</span>` : ''
        }${block.origin || (!known && g.calibratable) ? '' : `<span>${esc(originLabel(g))}</span>`
        }${g.calibratable ? `<button class="calib" type="button" data-keep="calib-${esc(g.id)}">${esc(action)}</button>` : ''}</div>`;

      b.lastElementChild.appendChild(row);
      if (known) {
        requestAnimationFrame(() =>
          gauge(row.querySelector('.bar'), g.percent, { height: 14, approximate: g.approximate, label: g.fullLabel || g.label }));
      }
      const calibBtn = row.querySelector('.calib');
      if (calibBtn) calibBtn.onclick = () => openCalibration(row, g);
    }
    out.appendChild(b);
  }
  host.replaceChildren(out);

  const ls = snap.liveStatus;
  if (ls && !ls.ok) {
    const wait = ls.nextAttemptIn > 0 ? ` ${t('live.retryIn', { n: Math.ceil(ls.nextAttemptIn / 60000) })}` : '';
    const titre = ls.waiting ? t('live.waiting') : t('live.unavailable');
    host.insertAdjacentHTML('beforeend',
      `<div class="note live-warn">
        <strong class="c-hot">${esc(titre)}</strong> ${esc(ls.error)}.${esc(wait)}
        ${esc(t('live.lastGood'))}
      </div>`);
  }
}

/**
 * Saisie du pourcentage réel.
 *
 * Le vrai taux d'occupation d'une fenêtre Claude n'existe nulle part en local :
 * `/usage` l'obtient en interrogeant l'API. TRACE ne peut donc que l'estimer —
 * sauf si l'utilisateur le lui dit. On remonte alors au plafond par produit en
 * croix, et toutes les lectures suivantes deviennent exactes.
 */
function openCalibration(row, g) {
  if (row.querySelector('.calib-form')) return;
  const form = document.createElement('form');
  form.className = 'calib-form';
  // eslint-disable-next-line no-unsanitized/property -- audité : balisage voulu du catalogue embarqué, paramètres numériques formatés
  form.innerHTML = `<span class="faint">${t('calib.prompt', { cmd: '<code>/usage</code>' })}</span>
    <span class="calib-input"><input type="number" min="1" max="100" step="1" required placeholder="72" aria-label="${esc(t('calib.aria'))}" /> %</span>
    <button class="btn primary" type="submit">${esc(t('calib.submit'))}</button>
    <button class="btn" type="button" data-cancel>${esc(t('calib.cancel'))}</button>
    <span class="calib-msg"></span>`;
  row.appendChild(form);
  form.querySelector('input').focus();

  const close = () => { form.remove(); releaseRender(); };
  form.onkeydown = (e) => { if (e.key === 'Escape') close(); };

  form.querySelector('[data-cancel]').onclick = close;
  form.onsubmit = async (e) => {
    e.preventDefault();
    const value = Number(form.querySelector('input').value);
    const msg = form.querySelector('.calib-msg');
    const res = await window.trace.calibrate(g.id, value);
    if (!res.ok) {
      msg.textContent = res.error;
      msg.className = 'calib-msg c-hot';
      return;
    }
    form.remove();
    // L'échelle vient de changer : sans relire, la jauge garderait l'ancienne
    // jusqu'au prochain cycle et le calage semblerait sans effet.
    if (await load()) requestRender();
  };
}

/**
 * Consommation dans le temps — série journalière et profil horaire réunis.
 *
 * Les deux répondaient à deux questions voisines dans deux cartes séparées :
 * « combien ai-je consommé au fil des jours » et « à quelles heures ». Un seul
 * panneau avec une bascule de granularité les rapproche, et permet surtout
 * d'appliquer la MÊME grandeur aux deux — le profil horaire ne montrait que
 * les tokens, alors que savoir à quelle heure part l'argent ou le carbone est
 * tout aussi parlant.
 */
function consumptionCard() {
  const s = card('span-12 chart', t('consumption.title'), esc(t(`metric.${metric}`)));

  const seg = (options, current, onPick) => {
    const el = document.createElement('div');
    el.className = 'seg';
    el.setAttribute('role', 'group');
    for (const [k, label] of options) {
      const b = document.createElement('button');
      b.textContent = label;
      b.dataset.keep = `seg-${k}`;
      b.setAttribute('aria-pressed', String(current === k));
      b.onclick = () => { onPick(k); chartActive = null; render(); };
      el.appendChild(b);
    }
    return el;
  };

  const head = s.querySelector('h2');
  const controls = document.createElement('div');
  controls.className = 'card-controls';
  controls.appendChild(seg([['day', t('consumption.byDay')], ['hour', t('consumption.byHour')]], grain, (k) => { grain = k; }));
  // À côté du titre et non dedans : un titre qui contient des boutons se lit
  // en entier à chaque saut d'un lecteur d'écran.
  const bar = document.createElement('div');
  bar.className = 'card-head';
  head.replaceWith(bar);
  bar.append(head, controls);

  const host = document.createElement('div');
  host.className = 'chart-host';
  host.dataset.keep = 'chart';
  // Dès maintenant, et non au dessin : le focus se repose avant lui.
  host.tabIndex = 0;
  s.appendChild(host);

  const pick = { tokens: (x) => x.tokens.total ?? x.tokens, cost: (x) => x.costUSD, carbon: (x) => x.gramsCO2e }[metric];
  const part = { tokens: (m) => m.total, cost: (m) => m.costUSD, carbon: (m) => m.gramsCO2e }[metric];
  const format = { tokens, cost: usd, carbon: co2 }[metric];
  const color = { tokens: 'var(--tokens)', cost: 'var(--cost)', carbon: 'var(--carbon)' }[metric];

  let data;
  let legend = [];
  if (grain === 'day') {
    const rank = modelRanks(snap.report.daily);
    const seen = new Set();
    data = snap.report.daily.map((d) => {
      const segments = daySegments(d, rank, pick(d), part);
      for (const x of segments) if (x.value > 0) seen.add(x.label);
      return {
        title: longDate(d.date), axis: shortDate(d.date), segments,
        lines: d.requests ? [t('chart.requests', { n: nf(d.requests) })] : [],
      };
    });
    legend = [...rank.names, t('chart.other'), t('chart.unattributed')]
      .filter((n) => seen.has(n))
      .map((label) => [label, shadeOf(label, rank)]);
  } else {
    // Les heures creuses restent visibles : un profil de travail se lit autant
    // par ses trous que par ses pics.
    const now = new Date().getHours();
    data = snap.report.hours.map((x) => {
      const hour = t('consumption.hourAxis', { n: String(x.hour).padStart(2, '0') });
      return {
        title: hour, axis: hour, highlight: x.hour === now,
        segments: [{ label: '', value: pick(x), shade: 0 }],
        lines: x.requests ? [t('chart.requests', { n: nf(x.requests) })] : [],
      };
    });
  }

  if (legend.length > 1) {
    const el = document.createElement('div');
    el.className = 'chart-legend';
    for (const [label, shade] of legend) {
      const item = document.createElement('span');
      const sw = document.createElement('i');
      sw.className = 'swatch';
      sw.style.background = color;
      sw.style.opacity = SHADES[shade];
      item.append(sw, label);
      el.appendChild(item);
    }
    s.appendChild(el);
  }

  const active = chartActive;
  requestAnimationFrame(() => {
    if (!host.isConnected) return;
    barChart(host, data, {
      color, format, active,
      split: legend.length > 1,
      label: t('chart.help', { label: `${t('consumption.title')}, ${t(`metric.${metric}`)}` }),
      onActive: (i) => { chartActive = i; },
    });
  });
  return s;
}

/** Les modèles de la période, du plus présent au plus rare. */
function modelRanks(daily) {
  const sum = new Map();
  for (const d of daily) for (const m of d.models) sum.set(m.label, (sum.get(m.label) || 0) + m.total);
  const all = [...sum].sort((a, b) => b[1] - a[1]).map(([label]) => label);
  // La dernière nuance va au reste — sauf s'il ne contient qu'un modèle :
  // « Autres » pour un seul nom cacherait ce qu'on peut dire.
  return { names: all.length <= SHADES.length ? all : all.slice(0, SHADES.length - 1) };
}

const shadeOf = (label, rank) => {
  const i = rank.names.indexOf(label);
  return i < 0 ? SHADES.length - 1 : i;
};

function daySegments(d, rank, total, part) {
  const by = new Map();
  for (const m of d.models) {
    const label = rank.names.includes(m.label) ? m.label : t('chart.other');
    by.set(label, (by.get(label) || 0) + (part(m) || 0));
  }
  const segments = [...by]
    .map(([label, value]) => ({ label, value, shade: shadeOf(label, rank) }))
    .sort((a, b) => a.shade - b.shade);
  // La barre vaut le total du jour, toujours : ce que la ventilation
  // n'explique pas se montre au lieu de raccourcir la barre.
  const rest = total - segments.reduce((a, s) => a + s.value, 0);
  if (rest > total * 0.005) segments.push({ label: t('chart.unattributed'), value: rest, shade: SHADES.length - 1 });
  return segments;
}

const longDate = (iso) => {
  const [y, m, d] = iso.split('-').map(Number);
  return new Intl.DateTimeFormat(intl(), { weekday: 'short', day: 'numeric', month: 'long' }).format(new Date(y, m - 1, d));
};

function modelsCard() {
  const s = card('', t('models.title'));
  const total = snap.report.totals.tokens.total || 1;
  const rows = snap.report.byModel.map((g) => {
    const m = g.models[0];
    const share = (g.tokens.total / total) * 100;
    return `<tr>
      <td><div class="name-cell" title="${esc(PROVIDER_LABEL[m.provider] || m.provider)}">${providerMark(m.provider)}<span>${esc(m.label)}</span></div></td>
      <td class="num">${tokens(g.tokens.total)}</td>
      <td class="num faint">${share < 0.1 ? `&lt; ${pct(0.1, 1)}` : pct(share, share < 10 ? 1 : 0)}</td>
      <td class="num">${nf(g.requests)}</td>
      <td class="num c-cost">${g.costUnknown ? '—' : usd(g.costUSD)}</td>
      <td class="num c-carbon">${co2(g.carbon.gramsCO2e.mid)}</td>
      ${changeCell(g, total)}</tr>`;
  }).join('');

  // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.insertAdjacentHTML('beforeend', `<table><thead><tr>
      <th>${esc(t('models.col'))}</th><th>${esc(t('col.tokens'))}</th><th>${esc(t('col.share'))}</th>
      <th>${esc(t('col.requests'))}</th><th>${esc(t('col.cost'))}</th><th>CO₂e</th>
      <th title="${esc(t('col.changeHelp'))}">${esc(t('col.change'))}</th>
    </tr></thead><tbody>${rows || `<tr><td colspan="7" class="faint">${esc(t('table.empty'))}</td></tr>`}</tbody></table>`);
  return s;
}

function breakdownCard() {
  const s = card('', t('breakdown.title'), esc(t('breakdown.aside')));
  const tok = snap.report.totals.tokens;
  const parts = [
    // Ce sont tous des tokens : l'ambre, en quatre intensités. Le bleu dirait
    // « argent » et la sarcelle « CO₂e ».
    { label: t('breakdown.cacheRead'), value: tok.cacheRead, shade: 0.3 },
    { label: t('breakdown.cacheWrite'), value: tok.cacheWrite, shade: 0.5 },
    { label: t('breakdown.input'), value: tok.input, shade: 0.75 },
    { label: t('breakdown.output'), value: tok.output, shade: 1 },
  ];
  const total = parts.reduce((a, p) => a + p.value, 0) || 1;

  // eslint-disable-next-line no-unsanitized/method -- audité : balisage voulu du catalogue embarqué, paramètres numériques formatés
  s.insertAdjacentHTML('beforeend', `<div class="share-bar" aria-hidden="true">${parts.map((p) => `<i style="flex-grow:${p.value / total};opacity:${p.shade}"></i>`).join('')}</div>
    <table><tbody>${parts.map((p) => `<tr>
      <td><div class="name-cell"><i class="swatch" style="background:var(--tokens);opacity:${p.shade}"></i><span>${esc(p.label)}</span></div></td>
      <td class="num">${tokens(p.value)}</td>
      <td class="num faint">${pct((p.value / total) * 100, 1)}</td></tr>`).join('')}</tbody></table>
    <div class="note" style="margin-top:11px">${t('breakdown.note', {
      ratio: `<strong class="num">${pct(snap.report.totals.cacheHitRatio * 100, 1)}</strong>`,
      without: `<strong class="num">${usd(snap.report.totals.costWithoutCacheUSD)}</strong>`,
      withCache: `<strong class="num">${usd(snap.report.totals.costUSD)}</strong>`,
    })}</div>`);
  const sub = subagentsBlock();
  if (sub) s.appendChild(sub);
  return s;
}

/**
 * La part des sous-agents dans l'usage de Claude Code. Ils travaillent hors
 * de vue : sans cette ligne, leur consommation se confond avec la vôtre.
 */
function subagentsBlock() {
  const a = snap.report.totals.subagents;
  if (!a) return null;
  const el = document.createElement('div');
  el.className = 'subagents';
  const some = a.tokens.total > 0;
  const share = a.share * 100;
  const cost = a.costUnknown && !a.costUSD ? '—' : usd(a.costUSD);
  // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  el.innerHTML = `<h3>${esc(t('breakdown.subagents'))}</h3>${some
    ? `<div class="sub-line"><span>${esc(t('breakdown.subagentsShare', { pct: pct(share, share < 10 ? 1 : 0) }))}</span></div>
       <div class="track"><i style="width:${Math.min(100, Math.max(0.5, share))}%"></i></div>
       <div class="faint num sub-detail">${esc(t('breakdown.subagentsDetail', { tokens: tokens(a.tokens.total), n: nf(a.requests), cost }))}</div>`
    : `<div class="faint">${esc(t('breakdown.subagentsNone'))}</div>`}`;
  return el;
}

/**
 * Ce que l'abonnement rapporte : l'usage du mois aux tarifs API, rapporté au
 * prix payé. Le mois en cours, comme le budget, et pour la même raison.
 */
function subscriptionCard() {
  const subs = snap.subscriptions || [];
  if (!subs.length) return null;
  const month = new Date(subs[0].monthStart).toLocaleDateString(intl(), { month: 'long', year: 'numeric' });
  const s = card('span-12', t('sub.title'), esc(month));

  for (const x of subs) {
    const product = x.family === 'openai' ? 'Codex' : 'Claude';
    const date = x.breakEvenAt
      ? new Date(x.breakEvenAt).toLocaleDateString(intl(), { day: 'numeric', month: 'long' }) : null;
    const reached = x.ratio >= 1;
    const verdict = reached ? (date ? t('sub.reached', { date }) : t('sub.reachedNoDate'))
      : date && x.breakEvenAt < x.monthEnd ? t('sub.expected', { date })
      : x.projectedUSD != null ? t('sub.notReached') : t('sub.notYet');
    // Le seuil reste sur la piste : c'est lui qu'on cherche du regard.
    const scale = Math.max(1.25, x.ratio * 1.05);

    // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
    s.insertAdjacentHTML('beforeend', `
      <div class="subscription">
        <div class="budget-line">
          ${providerMark(x.family, 14)}<span class="pname">${esc(product)}</span>
          <span class="v num c-cost">× ${nf(x.ratio, x.ratio < 10 ? 1 : 0)}</span>
          <span class="faint">${esc(t('sub.equivalent', { amount: usd(x.apiEquivalentUSD) }))} ${esc(t('sub.price', { amount: usd(x.monthlyUSD) }))}</span>
        </div>
        <div class="budget-bar" role="img" aria-label="${esc(t('sub.aria', { product, ratio: nf(x.ratio, 1) }))}">
          <div class="budget-fill" style="width:${(x.ratio / scale) * 100}%"></div>
          <div class="budget-mark" style="left:${100 / scale}%" title="${esc(t('sub.breakEven', { amount: usd(x.monthlyUSD) }))}"></div>
        </div>
        <div class="note"><strong class="verdict">${esc(verdict)}.</strong>
          ${x.projectedUSD != null ? esc(t('sub.projection', { amount: usd(x.projectedUSD), ratio: nf(x.projectedUSD / x.monthlyUSD, 1) })) : ''}
          ${x.costIncomplete ? `<strong class="c-hot">${esc(t('budget.incomplete'))}</strong>` : ''}</div>
      </div>`);
  }
  s.insertAdjacentHTML('beforeend', `<div class="note faint">${esc(t('sub.note'))}</div>`);
  return s;
}

function projectsCard() {
  const s = card('', t('projects.title'));
  const total = snap.report.totals.tokens.total || 1;
  const rows = snap.report.byProject.slice(0, 10).map((p) => `<tr>
      <td><div class="name-cell"><span>${esc(p.key)}</span></div></td>
      <td class="num">${tokens(p.tokens.total)}</td>
      <td class="num c-cost">${usd(p.costUSD)}</td>
      <td class="num c-carbon">${co2(p.carbon.gramsCO2e.mid)}</td>
      ${changeCell(p, total)}</tr>`).join('');
  // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.insertAdjacentHTML('beforeend', `<table><thead><tr><th>${esc(t('col.project'))}</th><th>${esc(t('col.tokens'))}</th>
    <th>${esc(t('col.cost'))}</th><th>CO₂e</th>
    <th title="${esc(t('col.changeHelp'))}">${esc(t('col.change'))}</th></tr></thead>
    <tbody>${rows || `<tr><td colspan="5" class="faint">${esc(t('table.empty'))}</td></tr>`}</tbody></table>`);
  return s;
}

function carbonCard() {
  const s = card('span-12', t('carbon.title'), esc(t('carbon.aside')));
  const c = snap.report.totals.carbon;
  const g = c.gramsCO2e;

  const grid = document.createElement('div');
  grid.className = 'carbon-grid';
  const left = document.createElement('div');
  const right = document.createElement('div');
  grid.append(left, right);
  s.appendChild(grid);

  left.appendChild(rangeBar(g.min, g.mid, g.max, co2));
  // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  left.insertAdjacentHTML('beforeend', `
    <h3>${esc(t('carbon.equivalents'))}</h3>
    <dl class="equivs">${snap.report.totals.equivalents.slice(0, 4).map((e) => `
      <div><dt class="num">${nf(e.amount, e.amount < 10 ? 1 : 0)}</dt><dd>${esc(e.label)}</dd></div>`).join('')}</dl>`);

  // L'eau ne se déduit pas du carbone : elle dépend du refroidissement du site
  // ET du mix électrique. Un bilan qui n'en parle pas laisse croire que le
  // carbone est le seul impact du calcul, ce qui est faux.
  if (c.waterL && c.waterL.mid > 0) {
    left.insertAdjacentHTML('beforeend', `
      <h3>${esc(t('carbon.water'))}</h3>
      <div class="water-line">
        <span class="num v">${water(c.waterL.mid)}</span>
        <span class="faint num">${water(c.waterL.min)} – ${water(c.waterL.max)}</span>
      </div>
      <div class="note legend">${esc(t('carbon.waterNote'))}</div>`);
  }

  right.append(sensitivityBlock(), uncertaintyBlock());

  // eslint-disable-next-line no-unsanitized/method -- audité : balisage voulu du catalogue embarqué, paramètres numériques formatés
  s.insertAdjacentHTML('beforeend', `
    <div class="note method">
      ${t('carbon.method')}
      <code>${esc((snap.config.carbon || {}).gridKey || 'us-average')}</code>${esc(t('carbon.gridEditable'))}
    </div>`);
  return s;
}

/**
 * Le même total sous quatre mix électriques.
 *
 * C'est l'hypothèse la plus contestable du calcul : personne ne sait où tourne
 * l'inférence. La montrer à côté du total vaut mieux que de la cacher derrière
 * lui — un lecteur voit d'un coup ce que le chiffre doit à une supposition de
 * géographie, et non à une mesure.
 */
function sensitivityBlock() {
  const rows = snap.report.totals.carbonSensitivity || [];
  const wrap = document.createElement('div');
  if (!rows.length) return wrap;

  const scale = Math.max(...rows.map((r) => r.gramsCO2e.mid)) || 1;
  const current = (snap.config.carbon || {}).gridKey || 'us-average';

  // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  wrap.innerHTML = `<h3>${esc(t('carbon.elsewhere'))}</h3>
    ${rows.map((r) => `
      <div class="sens${r.key === current ? ' on' : ''}">
        <span class="l">${esc(r.label)}</span>
        <span class="faint num i">${nf(r.intensity)} g/kWh</span>
        <span class="track"><i style="width:${Math.max(1, (r.gramsCO2e.mid / scale) * 100)}%"></i></span>
        <span class="num v">${co2(r.gramsCO2e.mid)}</span>
        <span class="faint num r">${r.ratio == null ? '' : `× ${nf(r.ratio, 2)}`}</span>
      </div>`).join('')}`;
  return wrap;
}

/**
 * D'où vient la fourchette, levier par levier.
 *
 * Une fourchette d'un ordre de grandeur se lit comme un aveu d'imprécision
 * générale. En pratique un seul terme domine, et c'est celui-là qu'il faut
 * aller corriger ou défendre. Chaque barre montre le rapport haut/bas que le
 * levier produit à lui seul, tous les autres figés.
 */
function uncertaintyBlock() {
  const levers = snap.report.totals.carbonUncertainty || [];
  const wrap = document.createElement('div');
  if (!levers.length) return wrap;

  const scale = Math.max(...levers.map((l) => l.ratio)) || 1;
  // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  wrap.innerHTML = `<h3>${esc(t('carbon.uncertainty'))}</h3>
    ${levers.map((l) => `
      <div class="lever" title="${esc(l.note)}">
        <span class="l">${esc(l.label)}</span>
        <span class="track"><i style="width:${Math.max(1, (l.ratio / scale) * 100)}%"></i></span>
        <span class="num v">× ${nf(l.ratio, 1)}</span>
      </div>`).join('')}
    <div class="note" style="margin-top:8px;max-width:78ch">${esc(t('carbon.uncertaintyNote'))}</div>`;
  return wrap;
}

/**
 * L'annexe méthodologique, à l'écran.
 *
 * Le registre des facteurs et celui des sources existaient déjà, et ne
 * sortaient nulle part : un total que l'utilisateur devait croire sur parole.
 * Le tableau est replié par défaut — il ne doit pas encombrer la lecture
 * courante, mais il doit être à un clic, pas à une lecture de code source.
 */
function methodologyCard() {
  const s = card('span-12', t('method.title'), esc(t('method.count', { n: snap.methodology.factors.length })));
  const unpinned = snap.methodology.unpinned || [];

  // Le bandeau n'est pas une alerte d'erreur : l'ordre de grandeur est bon.
  // Il dit ce qui manque pour qu'un chiffre passe d'« informatif » à
  // « opposable », et c'est une distinction qu'un livrable doit porter.
  if (unpinned.length) {
    s.insertAdjacentHTML('beforeend', `
      <div class="warn-band">
        <strong>${esc(t('method.unpinned', { n: unpinned.length }))}</strong>
        ${esc(t('method.unpinnedBody', {
          publishers: [...new Set(unpinned.map((u) => u.publisher.split(/[,(]/)[0].trim()))].join(' · '),
        }))}
      </div>`);
  }

  const groups = new Map();
  for (const f of snap.methodology.factors) {
    if (!groups.has(f.group)) groups.set(f.group, []);
    groups.get(f.group).push(f);
  }

  const det = document.createElement('details');
  det.className = 'annex';
  // Identifiant stable : `render()` reconstruit la carte, et sans lui l'annexe
  // se refermait toute seule sous les yeux de qui la lisait.
  det.id = 'method-annex';
  det.open = annexOpen;
  det.addEventListener('toggle', () => { annexOpen = det.open; });
  // eslint-disable-next-line no-unsanitized/property -- audité : balisage voulu du catalogue embarqué, paramètres numériques formatés
  det.innerHTML = `<summary>${esc(t('method.summary'))}</summary>
    ${[...groups].map(([group, rows]) => `
      <div class="annex-group">${esc(group)}</div>
      <table><thead><tr><th>${esc(t('method.colFactor'))}</th><th>${esc(t('method.colValue'))}</th>
      <th>${esc(t('method.colUnit'))}</th><th>${esc(t('method.colSource'))}</th></tr></thead>
      <tbody>${rows.map((r) => `
        <tr>
          <td>${esc(r.key)}${r.note ? `<div class="faint annex-note">${esc(r.note)}</div>` : ''}</td>
          <td class="num">${esc(r.value)}</td>
          <td class="faint">${esc(r.unit)}</td>
          <td class="faint annex-cite">${esc(r.citation)}</td>
        </tr>`).join('')}</tbody></table>`).join('')}
    <div class="note" style="margin-top:12px;max-width:78ch">${t('method.annexNote')}${esc(t('method.frenchNotes'))}</div>`;
  s.appendChild(det);
  return s;
}

function sourcesCard() {
  const s = card('', t('sources.title'));
  const wrap = document.createElement('div');
  for (const src of snap.sources) {
    const color = src.error ? 'var(--hot)'
      : src.eventsInRange || src.quota ? 'var(--ink)'
      : src.available ? 'var(--ink-faint)' : 'var(--rule)';
    const detail = src.error
      || (src.quota ? t('sources.windows', { n: src.quota })
      : src.eventsInRange ? t('sources.requests', { n: nf(src.eventsInRange) })
      : src.note
      || (src.events ? t('sources.idle') : t('sources.nothing')));
    const provider = { 'claude-code': 'anthropic', 'anthropic-oauth': 'anthropic', 'anthropic-api': 'anthropic',
      'codex-cli': 'openai', 'openai-api': 'openai' }[src.id] || 'unknown';
    // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
    wrap.insertAdjacentHTML('beforeend', `<div class="src">
        ${providerMark(provider, 13)}
        <div class="info"><div>${esc(src.label)}</div>
          <div class="sub"><i class="dot" style="background:${color}"></i>${esc(detail)}</div></div>
        <span class="count num faint" title="${esc(t('sources.indexed'))}">${src.events ? nf(src.events) : ''}</span></div>`);
  }
  s.appendChild(wrap);
  return s;
}

// ---------------------------------------------------------------------------
// Rendu
/**
 * Confrontation mesure locale / chiffre facturé.
 *
 * C'est la seule vérification EXTERNE dont TRACE dispose sur ses propres
 * chiffres. Tout le reste — tarifs, pondérations, facteurs carbone — se
 * vérifie par la méthode ; la volumétrie, elle, ne se vérifie que contre la
 * facture. Un écart durable dit soit qu'une autre machine consomme sur le même
 * compte, soit que la lecture des journaux se trompe. Les deux méritent d'être
 * vues plutôt que moyennées en silence.
 *
 * La carte n'apparaît que s'il y a matière à comparer : une clé Admin
 * renseignée ET des jours où les deux sources ont parlé.
 */
function reconciliationCard() {
  const rows = snap.report.reconciliation || [];
  if (!rows.length) return null;

  const s = card('', t('recon.title'), esc(t('recon.aside')));
  for (const r of rows) {
    const dir = r.deltaPct >= 0 ? t('recon.more') : t('recon.less');
    const ecart = Math.abs(r.deltaPct);
    // Sous 5 %, l'écart relève de l'arrondi des fenêtres journalières : on le
    // chiffre sans le colorer, pour ne pas transformer un accord en alarme.
    const cls = ecart < 5 ? 'faint' : 'c-hot';
    // eslint-disable-next-line no-unsanitized/method -- audité : balisage voulu du catalogue embarqué, paramètres numériques formatés
    s.insertAdjacentHTML('beforeend', `<div class="recon">
        <div class="recon-head">
          <span class="pname">${esc(PROVIDER_LABEL[r.family] || r.family)}</span>
          <span class="num ${cls}">${esc(ecart < 0.5 ? t('recon.negligible') : t('recon.delta', { pct: pct(ecart, 1), dir }))}</span>
        </div>
        <div class="recon-pair">
          <span>${t('recon.local', { amount: `<strong class="num">${tokens(r.local)}</strong>` })}</span>
          <span>${t('recon.billed', { amount: `<strong class="num">${tokens(r.billed)}</strong>` })}</span>
          <span class="faint">${esc(t('recon.days', { n: r.days.length }))}</span>
        </div>
      </div>`);
  }
  s.insertAdjacentHTML('beforeend', `<div class="note" style="margin-top:10px">${esc(t('recon.note'))}</div>`);
  return s;
}

// ---------------------------------------------------------------------------

/**
 * Ce qui doit survivre à un rendu.
 *
 * `render()` vide `#main` et reconstruit les neuf cartes. Tout ce que
 * l'utilisateur avait ouvert ou saisi disparaissait donc avec elles, à chaque
 * cycle de rafraîchissement : l'annexe méthodologique se refermait, et le
 * formulaire de calibrage — un champ où l'on recopie précisément le
 * pourcentage lu dans `/usage` — était effacé en cours de frappe.
 *
 * Deux réponses, parce que deux natures d'état. Ce qui se résume à un booléen
 * se mémorise et se repose (l'annexe). Ce qui ne se résume pas — une saisie en
 * cours, un focus — ne se restaure pas : on diffère le rendu jusqu'à ce que
 * l'interaction soit finie.
 */
let annexOpen = false;
/** La barre dont l'infobulle est ouverte : le graphique est refait à chaque rendu. */
let chartActive = null;
let renderPending = false;

/**
 * Vrai tant que l'utilisateur a la main dans une carte.
 *
 * On ne regarde que les champs de saisie, pas le focus en général : un bouton
 * de bascule garde le focus après le clic, et s'en tenir à `activeElement`
 * suspendait alors les rafraîchissements pour de bon.
 */
function interacting() {
  if (document.querySelector('.calib-form')) return true;
  const a = document.activeElement;
  return !!a && $('#main').contains(a) && /^(INPUT|SELECT|TEXTAREA)$/.test(a.tagName);
}

/**
 * Rendu demandé par un rafraîchissement de fond, donc annulable. Les rendus
 * provoqués par un clic de l'utilisateur appellent `render()` directement :
 * ils répondent à son geste, il n'y a rien à préserver.
 */
function requestRender() {
  if (interacting()) {
    renderPending = true;
    return;
  }
  renderPending = false;
  render();
}

/** Rattrape le rendu mis en attente, une fois l'interaction terminée. */
function releaseRender() {
  if (renderPending) requestRender();
}

function markRange() {
  for (const b of document.querySelectorAll('#range-seg button')) {
    b.setAttribute('aria-pressed', String(b.dataset.days === String(days)));
  }
}

function render() {
  if (!snap) return;
  $('#updated').textContent = snap.staleError ? t('ui.stale') : ago(snap.generatedAt);
  markRange();

  // L'horizon est écrit noir sur blanc : une période longue qui semble vide
  // doit s'expliquer par la source, pas laisser croire à une perte de données.
  const h = snap.dataHorizon;
  const since = h && h.from
    ? t('ui.dataSince', { date: new Date(h.from).toLocaleDateString(intl()) })
    : '';
  $('#horizon').textContent = since;
  // Fenêtre étroite : le texte cède la place, l'information reste au survol.
  $('#range-seg').title = since;

  // Ce que l'on refait perd le focus et l'infobulle ; on les repose ensuite.
  const focused = document.activeElement?.closest?.('[data-keep]')?.dataset.keep;
  const active = chartActive;

  renderUpdate();
  renderHero();
  chartActive = active;
  renderCards();

  if (focused) {
    [...document.querySelectorAll('[data-keep]')].find((el) => el.dataset.keep === focused)?.focus({ preventScroll: true });
  }
}

function renderCards() {
  const main = $('#main');
  if (!snap.report.eventCount) {
    const key = snap.loading ? 'loading' : 'empty';
    main.innerHTML = `<div class="empty-state" role="status">
      <h2>${esc(t(`${key}.title`))}</h2>
      <p class="note">${esc(t(`${key}.body`))}</p></div>`;
    return;
  }

  const budget = budgetCard();
  const subscription = subscriptionCard();
  // Côte à côte quand les deux existent : ils parlent du même mois.
  if (budget && subscription) for (const c of [budget, subscription]) c.classList.replace('span-12', 'span-6');
  const projects = projectsCard();
  const recon = reconciliationCard();

  // Deux colonnes qui s'empilent chacune pour soi : alignées rangée par rangée,
  // la plus courte des deux cartes traînait un grand vide.
  const column = (cls, ...items) => {
    const el = document.createElement('div');
    el.className = `col ${cls}`;
    el.append(...items.filter(Boolean));
    return el;
  };
  const cards = [consumptionCard(), budget, subscription,
                 column('wide', modelsCard(), projects), column('narrow', breakdownCard(), recon, sourcesCard()),
                 carbonCard(), methodologyCard()];
  // D'un seul geste : vider puis remplir faisait remonter la page de qui
  // lisait plus bas.
  main.replaceChildren(...cards.filter(Boolean));
}

// ---------------------------------------------------------------------------
// Nouvelle version
// ---------------------------------------------------------------------------

const DISMISSED = 'trace.update.dismissed';
let dismissed = null;
try { dismissed = window.localStorage.getItem(DISMISSED); } catch { /* stockage refusé : on ne retient rien */ }

function renderUpdate() {
  const el = $('#update');
  const u = snap.update;
  el.hidden = !u || u.version === dismissed;
  if (el.hidden) return;
  $('#update-text').textContent = t('update.available', { version: u.version });
  el.title = u.notes || '';
  $('#update-open').onclick = () => window.trace.openExternal(u.url);
  $('#update-dismiss').onclick = () => {
    dismissed = u.version;
    try { window.localStorage.setItem(DISMISSED, u.version); } catch { /* idem */ }
    el.hidden = true;
  };
}

// ---------------------------------------------------------------------------
// Réglages
// ---------------------------------------------------------------------------

/**
 * Liste des mix, dérivée du registre plutôt que recopiée : la version en dur
 * était déjà désynchronisable en silence — ajouter une zone dans `factors.js`
 * ne la faisait pas apparaître ici, et changer une intensité laissait un
 * libellé faux dans le menu.
 */
const gridOptions = () =>
  Object.entries(snap.methodology.grids)
    .sort((a, b) => a[1].value - b[1].value)
    .map(([k, g]) => [k, `${g.label} — ${g.value} g/kWh`]);

async function openSettings() {
  const cfg = await window.trace.getConfig();
  const body = $('#settings-body');
  // eslint-disable-next-line no-unsanitized/property -- audité : balisage voulu du catalogue embarqué, paramètres numériques formatés
  body.innerHTML = `
    <div class="field">
      <label for="lang">${esc(t('set.language'))}</label>
      <div class="help">${esc(t('set.languageHelp'))}</div>
      <select id="lang">${[['auto', t('set.language.auto')], ['fr', t('set.language.fr')], ['en', t('set.language.en')]]
        .map(([k, l]) => `<option value="${k}" ${(cfg.locale || 'auto') === k ? 'selected' : ''}>${esc(l)}</option>`).join('')}</select>
    </div>
    <div class="field">
      <label for="sc">${esc(t('set.shortcut'))}</label>
      <div class="help">${esc(t('set.shortcutHelp'))}</div>
      <input type="text" id="sc" value="${esc(cfg.shortcut)}" />
      <div class="msg" id="sc-msg"></div>
    </div>
    <div class="field">
      <label class="switch"><input type="checkbox" id="alerts-on" ${(cfg.alerts || {}).enabled !== false ? 'checked' : ''} />
        ${esc(t('set.alerts'))}</label>
      <div class="help" style="margin-top:6px">${esc(t('set.alertsHelp'))}</div>
      <div class="row2" style="margin-top:6px">
        <input type="text" id="alerts-th" value="${esc(((cfg.alerts || {}).thresholds || [80, 95]).join(', '))}"
               aria-label="${esc(t('set.thresholdsAria'))}" placeholder="80, 95" />
        <span class="faint">${esc(t('set.thresholdsUnit'))}</span>
      </div>
      <label class="switch" style="margin-top:8px"><input type="checkbox" id="alerts-proj" ${(cfg.alerts || {}).projection !== false ? 'checked' : ''} />
        ${esc(t('set.projection'))}</label>
      <div class="help" style="margin-top:6px">${t('set.projectionHelp')}</div>
    </div>
    <div class="field">
      <label for="budget">${esc(t('set.budget'))}</label>
      <div class="help">${esc(t('set.budgetHelp'))}</div>
      <div class="row2"><input type="number" id="budget" min="0" step="1" value="${cfg.budgetMonthlyUsd > 0 ? cfg.budgetMonthlyUsd : ''}" placeholder="—" /><span class="faint">${esc(t('set.budgetUnit'))}</span></div>
    </div>
    <div class="field">
      <div class="pair">
        <div><label for="sub-a">${esc(t('set.subAnthropic'))}</label>
          <div class="row2"><input type="number" id="sub-a" min="0" step="1" value="${cfg.subscriptions?.anthropic > 0 ? cfg.subscriptions.anthropic : ''}" placeholder="—" /><span class="faint">${esc(t('set.budgetUnit'))}</span></div></div>
        <div><label for="sub-o">${esc(t('set.subOpenai'))}</label>
          <div class="row2"><input type="number" id="sub-o" min="0" step="1" value="${cfg.subscriptions?.openai > 0 ? cfg.subscriptions.openai : ''}" placeholder="—" /><span class="faint">${esc(t('set.budgetUnit'))}</span></div></div>
      </div>
      <div class="help" style="margin:7px 0 0">${esc(t('set.subHelp'))}</div>
    </div>
    <div class="field">
      <label for="grid">${esc(t('set.grid'))}</label>
      <div class="help">${esc(t('set.gridHelp'))}</div>
      <select id="grid">${gridOptions().map(([k, l]) => `<option value="${esc(k)}" ${(cfg.carbon || {}).gridKey === k ? 'selected' : ''}>${esc(l)}</option>`).join('')}</select>
    </div>
    <div class="field">
      <label for="tray">${esc(t('set.tray'))}</label>
      <select id="tray">
        ${[['session', t('set.trayMetric.session')], ['tokens', t('metric.tokens')], ['cost', t('metric.cost')], ['carbon', t('metric.carbon')]]
          .map(([k, l]) => `<option value="${k}" ${cfg.trayMetric === k ? 'selected' : ''}>${esc(l)}</option>`).join('')}
      </select>
    </div>
    <div class="field">
      <label for="interval">${esc(t('set.interval'))}</label>
      <div class="row2"><input type="number" id="interval" min="15" max="3600" value="${cfg.refreshIntervalSec}" /><span class="faint">${esc(t('set.seconds'))}</span></div>
    </div>
    <div class="field">
      <label for="compact">${esc(t('set.compact'))}</label>
      <div class="help">${esc(t('set.compactHelp'))}</div>
      <div class="row2"><input type="number" id="compact" min="0" max="1095" value="${Number(cfg.compactAfterDays) || 0}" /><span class="faint">${esc(t('set.days'))}</span></div>
    </div>
    <div class="field">
      <label class="switch"><input type="checkbox" id="login" ${cfg.launchAtLogin ? 'checked' : ''} /> ${esc(t('set.launch'))}</label>
    </div>
    <div class="field">
      <label class="switch"><input type="checkbox" id="updates" ${cfg.checkUpdates !== false ? 'checked' : ''} />
        ${esc(t('set.updates'))}</label>
      <div class="help" style="margin-top:6px">${esc(t('set.updatesHelp'))}</div>
    </div>
    <div class="field">
      <label for="ak">${esc(t('set.anthropicKey'))}</label>
      <div class="help">${esc(t('set.anthropicKeyHelp'))}
        ${cfg.encryptionAvailable ? esc(t('set.keychainOk')) : `<strong class="c-hot">${esc(t('set.keychainKo'))}</strong>`}</div>
      <div class="row2"><input type="password" id="ak" placeholder="${esc(cfg.hasKeys?.anthropic ? t('set.keyStored') : 'sk-ant-admin…')}" />
        <button class="btn" id="save-ak">${esc(t('ui.save'))}</button></div>
      <div class="msg" id="ak-msg"></div>
    </div>
    <div class="field">
      <label for="ok">${esc(t('set.openaiKey'))}</label>
      <div class="help">${esc(t('set.openaiKeyHelp'))}</div>
      <div class="row2"><input type="password" id="ok" placeholder="${esc(cfg.hasKeys?.openai ? t('set.keyStored') : 'sk-admin-…')}" />
        <button class="btn" id="save-ok">${esc(t('ui.save'))}</button></div>
      <div class="msg" id="ok-msg"></div>
    </div>
    <div class="field" style="display:flex;gap:8px">
      <button class="btn primary" id="save-settings">${esc(t('ui.apply'))}</button>
      <span class="spacer" style="margin-left:auto"></span>
      <button class="btn" id="quit">${esc(t('ui.quit'))}</button>
    </div>`;

  const saveKey = (btn, provider, inputId, msgId) =>
    withPending(btn, t('ui.sending'), async () => {
      const input = document.getElementById(inputId);
      const msg = document.getElementById(msgId);
      const value = input.value.trim() || null;
      const res = await window.trace.setKey(provider, value);
      msg.textContent = res.ok ? t('set.keySaved') : res.error;
      msg.className = `msg ${res.ok ? 'c-carbon' : 'c-hot'}`;
      if (res.ok) {
        input.value = '';
        if (value) input.placeholder = t('set.keyStored');
      }
    });
  $('#save-ak').onclick = (e) => saveKey(e.currentTarget, 'anthropic', 'ak', 'ak-msg');
  $('#save-ok').onclick = (e) => saveKey(e.currentTarget, 'openai', 'ok', 'ok-msg');
  $('#quit').onclick = () => window.trace.quit();

  $('#save-settings').onclick = (e) =>
    withPending(e.currentTarget, t('ui.applying'), async () => {
      const amount = (sel) => (Number($(sel).value) > 0 ? Number($(sel).value) : null);
      const thresholds = $('#alerts-th').value.split(',')
        .map((v) => Number(v.trim()))
        .filter((v) => Number.isFinite(v) && v > 0 && v <= 100)
        .sort((a, b) => a - b);

      const res = await window.trace.setConfig({
        alerts: {
          enabled: $('#alerts-on').checked,
          thresholds: thresholds.length ? thresholds : [80, 95],
          projection: $('#alerts-proj').checked,
        },
        // Vide = rien de fixé : `null` efface la clé plutôt que d'en poser une à zéro.
        budgetMonthlyUsd: amount('#budget'),
        subscriptions: { anthropic: amount('#sub-a'), openai: amount('#sub-o') },
        locale: $('#lang').value,
        compactAfterDays: Math.max(0, Number($('#compact').value) || 0),
        checkUpdates: $('#updates').checked,
        shortcut: $('#sc').value.trim(),
        carbon: { ...(cfg.carbon || {}), gridKey: $('#grid').value },
        trayMetric: $('#tray').value,
        refreshIntervalSec: Number($('#interval').value) || 60,
        launchAtLogin: $('#login').checked,
      });
      // Changer de langue change tout l'écran, jusqu'aux libellés calculés
      // par le cœur : on reprend le catalogue avant de repeindre. Et tout
      // réglage peut changer un chiffre (budget, mix, abonnement) : on relit
      // dans tous les cas, plutôt que d'attendre le prochain cycle.
      if ((cfg.locale || 'auto') !== $('#lang').value) {
        initI18n(await window.trace.getStrings());
        applyStaticI18n();
        document.documentElement.lang = lang();
      }
      if (await load()) requestRender();

      // Un raccourci refusé — déjà pris par une autre application, ou de
      // syntaxe invalide — partait auparavant dans un `console.warn` que
      // personne ne lit, laissant un raccourci silencieusement inopérant.
      if (res && res.shortcutOk === false) {
        const msg = $('#sc-msg');
        msg.textContent = t('set.shortcutRefused');
        msg.className = 'msg c-hot';
        msg.scrollIntoView?.({ block: 'center' });
        return;
      }
      $('#settings').close();
      toast(t('ui.settingsApplied'));
    });

  $('#settings').showModal();
}

// ---------------------------------------------------------------------------

/**
 * Retour d'action.
 *
 * Plusieurs actions étaient totalement muettes — l'export notamment ne disait
 * ni qu'il travaillait, ni où le fichier avait atterri, ni qu'il avait échoué.
 * Une action sans réponse est indiscernable d'une action cassée.
 */
let toastTimer = null;
function toast(message, kind = 'ok') {
  let el = $('#toast');
  if (!el) {
    el = document.createElement('div');
    el.id = 'toast';
    document.body.appendChild(el);
  }
  el.textContent = message;
  el.className = `toast ${kind} shown`;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.remove('shown'), kind === 'error' ? 7000 : 4000);
}

/** Exécute une action en désactivant son bouton le temps qu'elle dure. */
async function withPending(button, label, fn) {
  if (button.disabled) return;
  const previous = button.textContent;
  button.disabled = true;
  button.classList.add('pending');
  if (label) button.textContent = label;
  try {
    return await fn();
  } finally {
    button.disabled = false;
    button.classList.remove('pending');
    if (label) button.textContent = previous;
  }
}

$('#range-seg').onclick = async (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  days = b.dataset.days === 'all' ? 'all' : Number(b.dataset.days);
  // Le bouton répond tout de suite ; les chiffres suivent.
  markRange();
  chartActive = null;
  if (await load()) render();
};
$('#refresh').onclick = (e) =>
  withPending(e.currentTarget, null, async () => {
    const before = snap && snap.liveStatus ? snap.liveStatus.ageMs : null;
    // Dépassé par une demande plus récente, ce relevé n'est plus à l'écran :
    // ce n'est pas à lui de dire où l'on en est.
    if (!(await load(() => window.trace.refresh({ days })))) return;
    requestRender();

    // Une action ne doit jamais rester sans réponse. Un report en cours
    // empêche le relevé : le dire, plutôt que de laisser croire à une panne.
    const ls = snap.liveStatus;
    if (ls && ls.waiting) {
      toast(t('toast.liveWaiting', { n: Math.ceil(ls.nextAttemptIn / 60000), error: ls.error }), 'error');
    } else if (ls && !ls.ok) {
      toast(t('toast.liveDown', { error: ls.error }), 'error');
    } else if (ls && before != null && ls.ageMs >= before) {
      toast(t('toast.alreadyFresh'));
    } else {
      toast(t('toast.refreshed'));
    }
  });

// ---------------------------------------------------------------------------
// Menu d'export
// ---------------------------------------------------------------------------

const EXPORTS = {
  csv: async () => {
    const res = await window.trace.exportCsv({ days });
    // `split(/[\\/]/)` : un chemin Windows sépare par des antislashs, et
    // `split('/')` rendait alors le chemin entier.
    if (res.ok) toast(t('toast.exported', { n: nf(res.rows), file: res.filePath.split(/[\\/]/).pop() }));
    else toast(t('toast.exportFailed', { error: res.error }), 'error');
  },
  report: async () => {
    const res = await window.trace.exportReport({ days });
    if (res.ok) toast(t('toast.reportExported', { file: res.filePath }));
    else toast(t('toast.exportFailed', { error: res.error }), 'error');
  },
};

const menu = $('#export-menu');
const menuItems = () => [...menu.querySelectorAll('[role="menuitem"]')];

function toggleMenu(open, focus = null) {
  menu.hidden = !open;
  $('#export').setAttribute('aria-expanded', String(open));
  if (open && focus != null) menuItems().at(focus).focus();
}

$('#export').onclick = (e) => toggleMenu(menu.hidden, e.detail === 0 ? 0 : null);
$('#export').onkeydown = (e) => {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
  e.preventDefault();
  toggleMenu(true, e.key === 'ArrowDown' ? 0 : -1);
};
menu.onkeydown = (e) => {
  const items = menuItems();
  const i = items.indexOf(document.activeElement);
  const to = { ArrowDown: (i + 1) % items.length, ArrowUp: (i - 1 + items.length) % items.length, Home: 0, End: items.length - 1 }[e.key];
  if (to != null) {
    e.preventDefault();
    items[to].focus();
  } else if (e.key === 'Tab') {
    toggleMenu(false);
  }
};
menu.onclick = (e) => {
  const item = e.target.closest('[data-export]');
  if (!item) return;
  toggleMenu(false);
  $('#export').focus();
  withPending($('#export'), null, EXPORTS[item.dataset.export]);
};
document.addEventListener('pointerdown', (e) => {
  if (!menu.hidden && !e.target.closest('.menu-wrap')) toggleMenu(false);
});
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || menu.hidden) return;
  toggleMenu(false);
  $('#export').focus();
});

$('#settings-btn').onclick = openSettings;
$('#close-settings').onclick = () => $('#settings').close();

window.trace.onUpdate(async () => { if (await load()) requestRender(); });

// Un redimensionnement émet des dizaines d'événements par seconde ; chacun
// déclenchait un rendu complet avec régénération de tous les SVG. On coalesce
// sur une frame d'affichage : au plus un rendu par rafraîchissement écran.
let resizePending = false;
window.addEventListener('resize', () => {
  if (resizePending || !snap) return;
  resizePending = true;
  requestAnimationFrame(() => {
    resizePending = false;
    requestRender();
  });
});

(async () => {
  // Le catalogue AVANT le premier rendu : peindre puis corriger ferait
  // clignoter l'écran sur des clés brutes.
  initI18n(await window.trace.getStrings());
  applyStaticI18n();
  // `lang` pilote la césure et la ponctuation du navigateur : le laisser à
  // « fr » sur une page anglaise produit des espaces insécables avant les
  // deux-points là où l'anglais n'en veut pas.
  document.documentElement.lang = lang();
  if (await load()) render();
  setInterval(() => { if (snap && !snap.staleError) $('#updated').textContent = ago(snap.generatedAt); }, 5000);
})();
