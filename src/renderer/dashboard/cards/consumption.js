import { nf, tokens, usd, co2, shortDate, esc } from '../../shared/format.js';
import { barChart, SHADES } from '../../shared/charts.js';
import { t, intl } from '../../shared/i18n.js';
import { card } from './common.js';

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
export function consumptionCard(ctx) {
  const { snap, metric, grain } = ctx;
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
      b.onclick = () => { onPick(k); ctx.chartActive = null; ctx.render(); };
      el.appendChild(b);
    }
    return el;
  };

  const head = s.querySelector('h2');
  const controls = document.createElement('div');
  controls.className = 'card-controls';
  controls.appendChild(seg([['day', t('consumption.byDay')], ['hour', t('consumption.byHour')]], grain, (k) => { ctx.grain = k; }));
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

  const active = ctx.chartActive;
  requestAnimationFrame(() => {
    if (!host.isConnected) return;
    barChart(host, data, {
      color, format, active,
      split: legend.length > 1,
      label: t('chart.help', { label: `${t('consumption.title')}, ${t(`metric.${metric}`)}` }),
      onActive: (i) => { ctx.chartActive = i; },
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
