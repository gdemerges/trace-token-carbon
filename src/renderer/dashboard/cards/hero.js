import { nf, tokens, usd, knownCost, co2, energy, esc } from '../../shared/format.js';
import { t } from '../../shared/i18n.js';
import { $ } from '../dom.js';
import { trendChip } from './common.js';
import { renderGauges } from './gauges.js';

export function renderHero(ctx) {
  const { snap, metric } = ctx;
  renderGauges(ctx);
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
    fig('cost', t('hero.cost'), knownCost(tot), chip(tr.cost), esc(t('hero.cacheSaved', { amount: usd(tot.cacheSavingsUSD) }))),
    fig('carbon', t('hero.carbon'), co2(c.mid), chip(tr.carbon), `${co2(c.min)} – ${co2(c.max)}`),
    fig(null, t('hero.energy'), energy(tot.carbon.energyWh.mid), '', `${energy(tot.carbon.energyWh.min)} – ${energy(tot.carbon.energyWh.max)}`),
  ].join('');
  for (const b of document.querySelectorAll('#figures [data-metric]')) {
    b.onclick = () => { ctx.metric = b.dataset.metric; ctx.chartActive = null; ctx.render(); };
  }
  for (const el of document.querySelectorAll('#figures .trend')) el.title = t('hero.versus');
}
