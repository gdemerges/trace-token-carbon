// Où vont les tokens : par modèle, par nature, par projet.

import { nf, tokens, usd, knownCost, co2, pct, esc } from '../../shared/format.js';
import { providerMark, PROVIDER_LABEL } from '../../shared/marks.js';
import { t, intl } from '../../shared/i18n.js';
import { card, changeCell } from './common.js';

export function modelsCard(ctx) {
  const s = card('', t('models.title'));
  const total = ctx.snap.report.totals.tokens.total || 1;
  const rows = ctx.snap.report.byModel.map((g) => {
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
  s.appendChild(pricesNote(ctx.snap.prices));
  return s;
}

/**
 * De quand datent les tarifs : un prix public change sans prévenir, et un coût
 * calculé sur une vieille grille a l'air tout aussi juste qu'un autre.
 */
function pricesNote({ readOn, ageDays, stale }) {
  const el = document.createElement('div');
  el.className = 'note prices-note';
  const [y, m, d] = readOn.split('-').map(Number);
  const date = new Date(y, m - 1, d).toLocaleDateString(intl(), { day: 'numeric', month: 'long', year: 'numeric' });
  el.textContent = t('prices.readOn', { date });
  if (stale) {
    const warn = document.createElement('strong');
    warn.className = 'c-hot';
    warn.textContent = t('prices.stale', { n: ageDays });
    el.append(' ', warn);
  }
  return el;
}

export function breakdownCard(ctx) {
  const s = card('', t('breakdown.title'), esc(t('breakdown.aside')));
  const tok = ctx.snap.report.totals.tokens;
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
      ratio: `<strong class="num">${pct(ctx.snap.report.totals.cacheHitRatio * 100, 1)}</strong>`,
      without: `<strong class="num">${usd(ctx.snap.report.totals.costWithoutCacheUSD)}</strong>`,
      withCache: `<strong class="num">${usd(ctx.snap.report.totals.costUSD)}</strong>`,
    })}</div>`);
  const sub = subagentsBlock(ctx);
  if (sub) s.appendChild(sub);
  return s;
}

/**
 * La part des sous-agents dans l'usage de Claude Code. Ils travaillent hors
 * de vue : sans cette ligne, leur consommation se confond avec la vôtre.
 */
function subagentsBlock(ctx) {
  const a = ctx.snap.report.totals.subagents;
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

export function projectsCard(ctx) {
  const s = card('', t('projects.title'));
  const total = ctx.snap.report.totals.tokens.total || 1;
  const rows = ctx.snap.report.byProject.slice(0, 10).map((p) => `<tr>
      <td><div class="name-cell"><span>${esc(p.key)}</span></div></td>
      <td class="num">${tokens(p.tokens.total)}</td>
      <td class="num c-cost">${knownCost(p)}</td>
      <td class="num c-carbon">${co2(p.carbon.gramsCO2e.mid)}</td>
      ${changeCell(p, total)}</tr>`).join('');
  // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.insertAdjacentHTML('beforeend', `<table><thead><tr><th>${esc(t('col.project'))}</th><th>${esc(t('col.tokens'))}</th>
    <th>${esc(t('col.cost'))}</th><th>CO₂e</th>
    <th title="${esc(t('col.changeHelp'))}">${esc(t('col.change'))}</th></tr></thead>
    <tbody>${rows || `<tr><td colspan="5" class="faint">${esc(t('table.empty'))}</td></tr>`}</tbody></table>`);
  return s;
}
