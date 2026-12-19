import { nf, tokens, usd, co2, esc } from '../../shared/format.js';
import { t, intl } from '../../shared/i18n.js';
import { card } from './common.js';

export const importedOn = (m) =>
  t('machines.importedOn', { date: new Date(m.exportedAt).toLocaleDateString(intl(), { day: 'numeric', month: 'short' }) });

/**
 * La part de chaque poste. N'existe qu'une fois un historique importé : avec un
 * seul poste, elle répéterait les totaux.
 */
export function machinesCard(ctx) {
  const machines = ctx.snap.machines || [];
  if (!machines.length) return null;
  const s = card('', t('machines.title'));
  const rows = machines.map((m) => `<tr>
      <td><div class="name-cell"><span>${esc(m.name)}</span> <span class="faint">${esc(m.id ? importedOn(m) : t('machines.here'))}</span></div></td>
      <td class="num">${tokens(m.tokens)}</td>
      <td class="num">${nf(m.requests)}</td>
      <td class="num c-cost">${m.costUnknown && !m.costUSD ? '—' : usd(m.costUSD)}</td>
      <td class="num c-carbon">${co2(m.gramsCO2e)}</td></tr>`).join('');
  // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.insertAdjacentHTML('beforeend', `<table><thead><tr><th>${esc(t('machines.col'))}</th><th>${esc(t('col.tokens'))}</th>
    <th>${esc(t('col.requests'))}</th><th>${esc(t('col.cost'))}</th><th>CO₂e</th></tr></thead><tbody>${rows}</tbody></table>
    <div class="note" style="margin-top:11px">${esc(t('machines.note'))}</div>`);
  return s;
}
