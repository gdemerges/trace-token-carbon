import { esc } from '../../shared/format.js';
import { t } from '../../shared/i18n.js';
import { card } from './common.js';

/**
 * L'annexe méthodologique, à l'écran.
 *
 * Le registre des facteurs et celui des sources existaient déjà, et ne
 * sortaient nulle part : un total que l'utilisateur devait croire sur parole.
 * Le tableau est replié par défaut — il ne doit pas encombrer la lecture
 * courante, mais il doit être à un clic, pas à une lecture de code source.
 */
export function methodologyCard(ctx) {
  const s = card('span-12', t('method.title'), esc(t('method.count', { n: ctx.snap.methodology.factors.length })));
  const unpinned = ctx.snap.methodology.unpinned || [];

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
  for (const f of ctx.snap.methodology.factors) {
    if (!groups.has(f.group)) groups.set(f.group, []);
    groups.get(f.group).push(f);
  }

  const det = document.createElement('details');
  det.className = 'annex';
  // Identifiant stable : `render()` reconstruit la carte, et sans lui l'annexe
  // se refermait toute seule sous les yeux de qui la lisait.
  det.id = 'method-annex';
  det.open = ctx.annexOpen;
  det.addEventListener('toggle', () => { ctx.annexOpen = det.open; });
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
