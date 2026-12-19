import { nf, co2, water, esc } from '../../shared/format.js';
import { rangeBar } from '../../shared/charts.js';
import { t } from '../../shared/i18n.js';
import { card } from './common.js';

export function carbonCard(ctx) {
  const s = card('span-12', t('carbon.title'), esc(t('carbon.aside')));
  const c = ctx.snap.report.totals.carbon;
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
    <dl class="equivs">${ctx.snap.report.totals.equivalents.slice(0, 4).map((e) => `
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

  right.append(sensitivityBlock(ctx), uncertaintyBlock(ctx));

  // eslint-disable-next-line no-unsanitized/method -- audité : balisage voulu du catalogue embarqué, paramètres numériques formatés
  s.insertAdjacentHTML('beforeend', `
    <div class="note method">
      ${t('carbon.method')}
      <code>${esc((ctx.snap.config.carbon || {}).gridKey || 'us-average')}</code>${esc(t('carbon.gridEditable'))}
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
function sensitivityBlock(ctx) {
  const rows = ctx.snap.report.totals.carbonSensitivity || [];
  const wrap = document.createElement('div');
  if (!rows.length) return wrap;

  const scale = Math.max(...rows.map((r) => r.gramsCO2e.mid)) || 1;
  const current = (ctx.snap.config.carbon || {}).gridKey || 'us-average';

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
function uncertaintyBlock(ctx) {
  const levers = ctx.snap.report.totals.carbonUncertainty || [];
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
