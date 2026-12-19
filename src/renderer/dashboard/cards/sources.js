import { nf, tokens, pct, esc } from '../../shared/format.js';
import { providerMark, PROVIDER_LABEL } from '../../shared/marks.js';
import { t } from '../../shared/i18n.js';
import { card } from './common.js';

export function sourcesCard(ctx) {
  const s = card('', t('sources.title'));
  const wrap = document.createElement('div');
  for (const src of ctx.snap.sources) {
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
export function reconciliationCard(ctx) {
  const rows = ctx.snap.report.reconciliation || [];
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
