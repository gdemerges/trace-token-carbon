// La vue Équipe : le coût de chaque personne de l'organisation, un mois à la
// fois. Elle a sa propre lecture, parce qu'elle interroge les fournisseurs :
// les cycles de fond de l'instantané ne la touchent pas.

import { nf, tokens, usd, pct, esc } from '../shared/format.js';
import { t, intl } from '../shared/i18n.js';
import { $ } from './dom.js';
import { toast, withPending } from './feedback.js';
import { card } from './cards/common.js';

let request = 0;

export async function loadTeam(ctx, { force = false } = {}) {
  const mine = ++request;
  const state = ctx.team;
  state.loading = true;
  state.error = null;
  if (!state.report) renderTeam(ctx);
  let res;
  try {
    res = await window.trace.getTeam(state.month, force);
  } catch (e) {
    res = { ok: false, error: String(e?.message || e) };
  }
  // Un autre mois a été choisi entre-temps : sa réponse l'emporte.
  if (mine !== request) return;
  state.loading = false;
  state.error = res.ok ? null : res.error;
  state.report = res.ok ? res.report : null;
  if (res.ok) state.month = res.report.month;
  renderTeam(ctx);
}

/** « novembre 2026 ». Le mois est en temps universel, comme les factures. */
const monthLabel = (m) =>
  new Date(`${m}-01T00:00:00Z`).toLocaleDateString(intl(), { month: 'long', year: 'numeric', timeZone: 'UTC' });

const money = (v) => (v == null ? '—' : usd(v));
const volume = (v) => (v == null ? '—' : tokens(v));

function who(m) {
  if (m.label) return m.label;
  if (m.kind === 'person') return t('team.person', { n: m.rank });
  return m.kind === 'service' ? t('team.service', { n: m.rank }) : t('team.unattributed');
}

export function renderTeam(ctx) {
  const root = $('#team');
  const { report, error, loading } = ctx.team;
  if (!report) {
    const body = error || (loading ? t('team.loading') : '');
    const el = document.createElement('div');
    el.className = 'empty-state';
    el.setAttribute('role', 'status');
    const p = document.createElement('p');
    p.className = `note ${error ? 'c-hot' : ''}`;
    p.textContent = body;
    el.append(p);
    root.replaceChildren(el);
    return;
  }
  const focused = document.activeElement?.id === 'team-month';
  root.replaceChildren(...[summaryCard(ctx, report), membersCard(report), sourcesCard(ctx, report)].filter(Boolean));
  if (focused) $('#team-month').focus({ preventScroll: true });
}

function summaryCard(ctx, r) {
  const s = document.createElement('section');
  s.className = 'card panel';
  const options = r.months.map((m, i) => {
    const label = i === 0 ? t('team.monthPartial', { month: monthLabel(m) }) : monthLabel(m);
    return `<option value="${esc(m)}" ${m === r.month ? 'selected' : ''}>${esc(label)}</option>`;
  }).join('');
  const figures = [
    [t('team.cost'), money(r.costUSD), 'c-cost'],
    [t('team.people'), nf(r.people), ''],
    [t('team.avg'), money(r.perPersonUSD), ''],
    [t('col.tokens'), volume(r.tokens), 'c-tokens'],
    ...(r.budgetUSD ? [[t('team.budget', { budget: usd(r.budgetUSD) }), nf(r.overBudget), r.overBudget ? 'c-hot' : '']] : []),
  ].map(([k, v, cls]) => `<div><div class="k">${esc(k)}</div><div class="v num ${cls}">${esc(v)}</div></div>`).join('');
  // Un total amputé doit se voir à côté du chiffre, pas plus bas.
  const incomplete = r.sources.some((x) => x.error) ? `<div class="note c-hot" style="margin-top:10px">${esc(t('team.incomplete'))}</div>` : '';
  // eslint-disable-next-line no-unsanitized/property -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.innerHTML = `<div class="card-head"><h2>${esc(t('ui.view.team'))}</h2>
      <div class="team-tools">
        <select id="team-month" aria-label="${esc(t('team.month'))}">${options}</select>
        <button type="button" class="btn" id="team-export" ${r.members.length ? '' : 'disabled'}>${esc(t('ui.export'))}</button>
      </div></div>
    <div class="team-figures">${figures}</div>${incomplete}`;

  s.querySelector('#team-month').onchange = (e) => {
    ctx.team.month = e.target.value;
    ctx.team.report = null;
    loadTeam(ctx);
  };
  s.querySelector('#team-export').onclick = (e) => withPending(e.currentTarget, null, async () => {
    const res = await window.trace.exportTeam(r.month);
    if (res.ok) toast(t('team.exported', { n: nf(res.rows), file: res.filePath.split(/[\\/]/).pop() }));
    else toast(t('toast.exportFailed', { error: res.error }), 'error');
  });
  return s;
}

function membersCard(r) {
  if (!r.members.length) {
    // Une source en échec n'est pas un mois sans dépense : elle le dit plus bas.
    if (r.sources.some((x) => x.error)) return null;
    const el = document.createElement('div');
    el.className = 'empty-state';
    el.innerHTML = `<h2>${esc(t('team.empty.title'))}</h2><p class="note">${esc(t('team.empty.body'))}</p>`;
    return el;
  }
  const row = (m) => {
    const share = m.costUSD != null && r.costUSD > 0 ? (m.costUSD / r.costUSD) * 100 : null;
    const models = m.models.slice(0, 2).map((x) => x.label).join(', ') + (m.models.length > 2 ? ` +${m.models.length - 2}` : '');
    return `<tr>
      <td><div class="name-cell"><span>${esc(who(m))}</span>${m.overBudget ? ` <span class="c-hot">${esc(t('team.budgetOver'))}</span>` : ''}</div></td>
      <td class="faint" title="${esc(m.models.map((x) => x.label).join(', '))}">${esc(models || '—')}</td>
      <td class="num">${esc(volume(m.tokens))}</td>
      <td class="team-share">${share == null ? '' : `<div class="track"><i style="width:${Math.min(100, Math.max(0, share)).toFixed(1)}%"></i></div>`}</td>
      <td class="num">${esc(pct(share))}</td>
      <td class="num c-cost">${esc(money(m.costUSD))}</td></tr>`;
  };
  const people = r.members.filter((m) => m.kind === 'person');
  const others = r.members.filter((m) => m.kind !== 'person');
  const s = card('', t('team.people'), r.namesShown ? '' : esc(t('team.hidden')));
  // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.insertAdjacentHTML('beforeend', `<table><thead><tr><th>${esc(t('team.col.who'))}</th><th>${esc(t('team.col.models'))}</th>
    <th>${esc(t('col.tokens'))}</th><th colspan="2">${esc(t('team.col.share'))}</th><th>${esc(t('col.cost'))}</th></tr></thead>
    <tbody>${people.map(row).join('')}${others.length ? `<tr class="team-group"><td colspan="6">${esc(t('team.nonPerson'))}</td></tr>${others.map(row).join('')}` : ''}</tbody></table>`);
  return s;
}

function sourcesCard(ctx, r) {
  const day = (ts) => new Date(ts).toLocaleString(intl(), { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
  const rows = r.sources.map((x) => {
    const imported = x.id === 'claude-report';
    const notes = [
      x.refreshedAt ? t(imported ? 'team.importedOn' : 'team.upTo', { date: day(x.refreshedAt) }) : null,
      x.ignored ? t('team.source.ignored') : null,
      imported || x.id === 'claude-enterprise' ? t('team.seatNote') : null,
    ].filter(Boolean);
    return `<div class="src team-src"><div class="info"><div>${esc(t(`team.source.${x.id}`))}</div>
      <div class="sub">${esc(notes.join(' · '))}</div>
      ${x.error || x.warning ? `<div class="sub c-hot">${esc(x.error || x.warning)}</div>` : ''}</div>
      <span class="num ${x.ignored ? 'faint' : 'c-cost'}">${esc(money(x.costUSD))}</span>
      ${imported ? `<button type="button" class="btn" id="team-remove">${esc(t('team.remove'))}</button>` : ''}</div>`;
  }).join('');
  const s = card('', t('team.sources'));
  // eslint-disable-next-line no-unsanitized/method -- audité : texte échappé par esc(), nombres formatés, fragments construits ici
  s.insertAdjacentHTML('beforeend', `${rows}
    <div class="machine-actions" style="margin-top:12px">
      <button type="button" class="btn" id="team-import">${esc(t('team.import'))}</button>
      <input type="file" id="team-file" accept=".csv,text/csv" hidden /></div>
    <div class="note" style="margin-top:8px">${esc(t('team.importHelp'))}</div>
    <div class="note" style="margin-top:8px">${esc(t('team.note'))}</div>`);

  const input = s.querySelector('#team-file');
  s.querySelector('#team-import').onclick = () => input.click();
  input.onchange = async () => {
    const file = input.files[0];
    if (!file) return;
    const res = await window.trace.importTeamReport(r.month, await file.text());
    input.value = '';
    if (!res.ok) {
      toast(res.error, 'error');
      return;
    }
    toast(t('team.imported', { month: monthLabel(r.month), n: nf(res.people) }));
    await loadTeam(ctx);
  };

  const drop = s.querySelector('#team-remove');
  if (drop) {
    // Deux clics : le fichier d'origine n'existe peut-être plus.
    let armed = false;
    drop.onclick = () => {
      if (!armed) {
        armed = true;
        drop.textContent = t('team.removeConfirm');
        drop.classList.add('c-hot');
        return;
      }
      withPending(drop, null, async () => {
        const res = await window.trace.removeTeamReport(r.month);
        toast(res.ok ? t('team.removed') : res.error, res.ok ? 'ok' : 'error');
        if (res.ok) await loadTeam(ctx);
      });
    };
  }
  return s;
}
