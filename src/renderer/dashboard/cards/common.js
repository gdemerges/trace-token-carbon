import { nf, tokens, usd, esc } from '../../shared/format.js';
import { t } from '../../shared/i18n.js';

export function trendChip(value, significant, inverse = true) {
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
export function changeCell(g, total) {
  const v = g.versusPrevious;
  if (!v) return `<td class="num faint">${esc(t('col.new'))}</td>`;
  const significant = v.tokens > Math.max(1000, total * 0.02);
  const title = t('col.changeTitle', { tokens: tokens(v.tokens), cost: usd(v.costUSD) });
  return `<td class="num" title="${esc(title)}">${trendChip(v.tokensChange, significant)}</td>`;
}

export function card(cls, title, aside = '') {
  const s = document.createElement('section');
  s.className = `card panel ${cls}`;
  // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.innerHTML = `<h2>${esc(title)}${aside ? `<span class="aside faint">${aside}</span>` : ''}</h2>`;
  return s;
}
