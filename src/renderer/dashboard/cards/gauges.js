import { tokens, pct, esc } from '../../shared/format.js';
import { gauge } from '../../shared/charts.js';
import { providerMark } from '../../shared/marks.js';
import { groupByProduct, originLabel, timingLabel, projectionLabel } from '../../shared/gauges.js';
import { t } from '../../shared/i18n.js';
import { $ } from '../dom.js';

/**
 * Les limites, en tête de page : c'est la seule information sur laquelle on
 * peut encore agir dans l'heure. Un bloc par produit, ses fenêtres côte à côte.
 */
export function renderGauges(ctx) {
  const { snap } = ctx;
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
      if (calibBtn) calibBtn.onclick = () => openCalibration(ctx, row, g);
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
function openCalibration(ctx, row, g) {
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

  const close = () => { form.remove(); ctx.releaseRender(); };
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
    if (await ctx.load()) ctx.requestRender();
  };
}
