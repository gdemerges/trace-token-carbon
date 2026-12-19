// Les cartes du mois en cours : budget et abonnement.

import { nf, usd, esc } from '../../shared/format.js';
import { providerMark } from '../../shared/marks.js';
import { t, intl } from '../../shared/i18n.js';
import { card } from './common.js';

/**
 * Le budget mensuel : où l'on en est, et où cela mène.
 *
 * Il décrit le MOIS EN COURS quelle que soit la période affichée : un plafond
 * mensuel comparé à une vue sur sept jours n'aurait aucun sens.
 */
export function budgetCard(ctx) {
  const b = ctx.snap.budget;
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
 * Ce que l'abonnement rapporte : l'usage du mois aux tarifs API, rapporté au
 * prix payé. Le mois en cours, comme le budget, et pour la même raison.
 */
export function subscriptionCard(ctx) {
  const subs = ctx.snap.subscriptions || [];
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
