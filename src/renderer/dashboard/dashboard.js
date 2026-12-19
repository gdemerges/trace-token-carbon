// Le tableau de bord : lecture, rendu d'ensemble et barre d'outils. Chaque carte
// a son module dans `cards/`, les réglages le leur.

import { nf, ago, esc } from '../shared/format.js';
import { initI18n, applyStaticI18n, t, intl, lang } from '../shared/i18n.js';
import { $ } from './dom.js';
import { toast, withPending } from './feedback.js';
import { openSettings } from './settings.js';
import { renderHero } from './cards/hero.js';
import { consumptionCard } from './cards/consumption.js';
import { budgetCard, subscriptionCard } from './cards/month.js';
import { modelsCard, breakdownCard, projectsCard } from './cards/usage.js';
import { machinesCard } from './cards/machines.js';
import { sourcesCard, reconciliationCard } from './cards/sources.js';
import { carbonCard } from './cards/carbon.js';
import { methodologyCard } from './cards/methodology.js';
import { loadTeam, renderTeam } from './team.js';

// Les feux de macOS recouvrent la barre ; ailleurs, rien à éviter.
if (/mac/i.test(navigator.platform || '')) document.documentElement.classList.add('mac');

/**
 * L'état de l'écran, et ce qu'une carte peut demander. Les cartes le reçoivent
 * en argument et n'en gardent aucun : tout ce qui survit à un rendu est ici.
 */
const ctx = {
  snap: null,
  days: 30,
  metric: 'tokens', // grandeur affichée
  grain: 'day', // granularité : 'day' (série) ou 'hour' (profil)
  /** La barre dont l'infobulle est ouverte : le graphique est refait à chaque rendu. */
  chartActive: null,
  annexOpen: false,
  /** 'mine' : ce poste ; 'team' : l'organisation, si la vue est activée. */
  view: 'mine',
  /** Le mois choisi et ce qu'il a rendu. Voir `team.js`. */
  team: { month: null, report: null, error: null, loading: false },
  /** Appelée après chaque rendu, par les réglages quand ils sont ouverts. */
  afterRender: null,
  load, render, requestRender, releaseRender, reloadTeam,
};

// ---------------------------------------------------------------------------
// Lecture
// ---------------------------------------------------------------------------

let request = 0;

/**
 * Demande l'instantané de la période choisie. Rend faux si une demande plus
 * récente est partie entre-temps.
 *
 * Les réponses n'arrivent pas toujours dans l'ordre : « Tout » puis « 7 j »
 * cliqués vite peignaient la première réponse lente par-dessus la bonne.
 */
async function load(fetch = () => window.trace.getSnapshot({ days: ctx.days })) {
  const mine = ++request;
  const next = await fetch();
  if (mine !== request) return false;
  ctx.snap = next;
  // La première passe de lecture n'est pas finie : le cœur préviendra, mais
  // une annonce émise avant que la page n'écoute serait perdue.
  if (ctx.snap.loading) setTimeout(() => { if (ctx.snap.loading) load().then((ok) => ok && requestRender()); }, 1500);
  return true;
}

// ---------------------------------------------------------------------------

/**
 * Ce qui doit survivre à un rendu.
 *
 * `render()` vide `#main` et reconstruit les neuf cartes. Tout ce que
 * l'utilisateur avait ouvert ou saisi disparaissait donc avec elles, à chaque
 * cycle de rafraîchissement : l'annexe méthodologique se refermait, et le
 * formulaire de calibrage — un champ où l'on recopie précisément le
 * pourcentage lu dans `/usage` — était effacé en cours de frappe.
 *
 * Deux réponses, parce que deux natures d'état. Ce qui se résume à un booléen
 * se mémorise et se repose (l'annexe). Ce qui ne se résume pas — une saisie en
 * cours, un focus — ne se restaure pas : on diffère le rendu jusqu'à ce que
 * l'interaction soit finie.
 */
let renderPending = false;

/**
 * Vrai tant que l'utilisateur a la main dans une carte.
 *
 * On ne regarde que les champs de saisie, pas le focus en général : un bouton
 * de bascule garde le focus après le clic, et s'en tenir à `activeElement`
 * suspendait alors les rafraîchissements pour de bon.
 */
function interacting() {
  if (document.querySelector('.calib-form')) return true;
  const a = document.activeElement;
  return !!a && $('#main').contains(a) && /^(INPUT|SELECT|TEXTAREA)$/.test(a.tagName);
}

/**
 * Rendu demandé par un rafraîchissement de fond, donc annulable. Les rendus
 * provoqués par un clic de l'utilisateur appellent `render()` directement :
 * ils répondent à son geste, il n'y a rien à préserver.
 */
function requestRender() {
  if (interacting()) {
    renderPending = true;
    return;
  }
  renderPending = false;
  render();
}

/** Rattrape le rendu mis en attente, une fois l'interaction terminée. */
function releaseRender() {
  if (renderPending) requestRender();
}

function markRange() {
  for (const b of document.querySelectorAll('#range-seg button')) {
    b.setAttribute('aria-pressed', String(b.dataset.days === String(ctx.days)));
  }
}

function render() {
  if (!ctx.snap) return;
  $('#updated').textContent = ctx.snap.staleError ? t('ui.stale') : ago(ctx.snap.generatedAt);
  markRange();

  // L'horizon est écrit noir sur blanc : une période longue qui semble vide
  // doit s'expliquer par la source, pas laisser croire à une perte de données.
  const h = ctx.snap.dataHorizon;
  const since = h && h.from
    ? t('ui.dataSince', { date: new Date(h.from).toLocaleDateString(intl()) })
    : '';
  $('#horizon').textContent = since;
  // Fenêtre étroite : le texte cède la place, l'information reste au survol.
  $('#range-seg').title = since;

  // Ce que l'on refait perd le focus et l'infobulle ; on les repose ensuite.
  const focused = document.activeElement?.closest?.('[data-keep]')?.dataset.keep;
  const active = ctx.chartActive;

  renderUpdate();
  showView();
  if (ctx.view === 'mine') {
    renderHero(ctx);
    ctx.chartActive = active;
    renderCards();
  }

  if (focused) {
    [...document.querySelectorAll('[data-keep]')].find((el) => el.dataset.keep === focused)?.focus({ preventScroll: true });
  }
  ctx.afterRender?.();
}

/** Ne montre que la vue choisie ; désactivée, la vue Équipe rend la main. */
function showView() {
  const enabled = !!ctx.snap.config.team?.enabled;
  if (!enabled) ctx.view = 'mine';
  const team = ctx.view === 'team';
  $('#view-seg').hidden = !enabled;
  for (const b of document.querySelectorAll('#view-seg button')) {
    b.setAttribute('aria-pressed', String(b.dataset.view === ctx.view));
  }
  $('#team').hidden = !team;
  // La période, l'export et l'horizon ne décrivent que ce poste.
  for (const sel of ['.hero', '#main', '#range-seg', '#horizon', '#export-wrap']) $(sel).hidden = team;
}

/** Relit la vue Équipe si elle est à l'écran, après un réglage ou une clé. */
function reloadTeam() {
  if (ctx.view === 'team') return loadTeam(ctx);
  ctx.team.report = null;
  return null;
}

function renderCards() {
  const main = $('#main');
  if (!ctx.snap.report.eventCount) {
    const key = ctx.snap.loading ? 'loading' : 'empty';
    main.innerHTML = `<div class="empty-state" role="status">
      <h2>${esc(t(`${key}.title`))}</h2>
      <p class="note">${esc(t(`${key}.body`))}</p></div>`;
    return;
  }

  const budget = budgetCard(ctx);
  const subscription = subscriptionCard(ctx);
  // Côte à côte quand les deux existent : ils parlent du même mois.
  if (budget && subscription) for (const c of [budget, subscription]) c.classList.replace('span-12', 'span-6');
  const projects = projectsCard(ctx);
  const recon = reconciliationCard(ctx);

  // Deux colonnes qui s'empilent chacune pour soi : alignées rangée par rangée,
  // la plus courte des deux cartes traînait un grand vide.
  const column = (cls, ...items) => {
    const el = document.createElement('div');
    el.className = `col ${cls}`;
    el.append(...items.filter(Boolean));
    return el;
  };
  const cards = [consumptionCard(ctx), budget, subscription,
                 column('wide', modelsCard(ctx), projects, machinesCard(ctx)), column('narrow', breakdownCard(ctx), recon, sourcesCard(ctx)),
                 carbonCard(ctx), methodologyCard(ctx)];
  // D'un seul geste : vider puis remplir faisait remonter la page de qui
  // lisait plus bas.
  main.replaceChildren(...cards.filter(Boolean));
}

// ---------------------------------------------------------------------------
// Nouvelle version
// ---------------------------------------------------------------------------

const DISMISSED = 'trace.update.dismissed';
let dismissed = null;
try { dismissed = window.localStorage.getItem(DISMISSED); } catch { /* stockage refusé : on ne retient rien */ }

function renderUpdate() {
  const el = $('#update');
  const u = ctx.snap.update;
  el.hidden = !u || u.version === dismissed;
  if (el.hidden) return;
  $('#update-text').textContent = t('update.available', { version: u.version });
  el.title = u.notes || '';
  $('#update-open').onclick = () => window.trace.openExternal(u.url);
  $('#update-dismiss').onclick = () => {
    dismissed = u.version;
    try { window.localStorage.setItem(DISMISSED, u.version); } catch { /* idem */ }
    el.hidden = true;
  };
}

// ---------------------------------------------------------------------------
// Barre d'outils
// ---------------------------------------------------------------------------

$('#view-seg').onclick = (e) => {
  const b = e.target.closest('button');
  if (!b || b.dataset.view === ctx.view) return;
  ctx.view = b.dataset.view;
  render();
  window.scrollTo?.(0, 0);
  if (ctx.view !== 'team') return;
  // Déjà lu, le mois s'affiche aussitôt ; le cœur dira s'il faut le relire.
  renderTeam(ctx);
  loadTeam(ctx);
};

$('#range-seg').onclick = async (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  ctx.days = b.dataset.days === 'all' ? 'all' : Number(b.dataset.days);
  // Le bouton répond tout de suite ; les chiffres suivent.
  markRange();
  ctx.chartActive = null;
  if (await load()) render();
};
$('#refresh').onclick = (e) =>
  withPending(e.currentTarget, null, async () => {
    if (ctx.view === 'team') {
      await loadTeam(ctx, { force: true });
      if (!ctx.team.error) toast(t('toast.refreshed'));
      return;
    }
    const before = ctx.snap && ctx.snap.liveStatus ? ctx.snap.liveStatus.ageMs : null;
    // Dépassé par une demande plus récente, ce relevé n'est plus à l'écran :
    // ce n'est pas à lui de dire où l'on en est.
    if (!(await load(() => window.trace.refresh({ days: ctx.days })))) return;
    requestRender();

    // Une action ne doit jamais rester sans réponse. Un report en cours
    // empêche le relevé : le dire, plutôt que de laisser croire à une panne.
    const ls = ctx.snap.liveStatus;
    if (ls && ls.waiting) {
      toast(t('toast.liveWaiting', { n: Math.ceil(ls.nextAttemptIn / 60000), error: ls.error }), 'error');
    } else if (ls && !ls.ok) {
      toast(t('toast.liveDown', { error: ls.error }), 'error');
    } else if (ls && before != null && ls.ageMs >= before) {
      toast(t('toast.alreadyFresh'));
    } else {
      toast(t('toast.refreshed'));
    }
  });

// ---------------------------------------------------------------------------
// Menu d'export
// ---------------------------------------------------------------------------

const EXPORTS = {
  csv: async () => {
    const res = await window.trace.exportCsv({ days: ctx.days });
    // `split(/[\\/]/)` : un chemin Windows sépare par des antislashs, et
    // `split('/')` rendait alors le chemin entier.
    if (res.ok) toast(t('toast.exported', { n: nf(res.rows), file: res.filePath.split(/[\\/]/).pop() }));
    else toast(t('toast.exportFailed', { error: res.error }), 'error');
  },
  report: async () => {
    const res = await window.trace.exportReport({ days: ctx.days });
    if (res.ok) toast(t('toast.reportExported', { file: res.filePath }));
    else toast(t('toast.exportFailed', { error: res.error }), 'error');
  },
};

const menu = $('#export-menu');
const menuItems = () => [...menu.querySelectorAll('[role="menuitem"]')];

function toggleMenu(open, focus = null) {
  menu.hidden = !open;
  $('#export').setAttribute('aria-expanded', String(open));
  if (open && focus != null) menuItems().at(focus).focus();
}

$('#export').onclick = (e) => toggleMenu(menu.hidden, e.detail === 0 ? 0 : null);
$('#export').onkeydown = (e) => {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
  e.preventDefault();
  toggleMenu(true, e.key === 'ArrowDown' ? 0 : -1);
};
menu.onkeydown = (e) => {
  const items = menuItems();
  const i = items.indexOf(document.activeElement);
  const to = { ArrowDown: (i + 1) % items.length, ArrowUp: (i - 1 + items.length) % items.length, Home: 0, End: items.length - 1 }[e.key];
  if (to != null) {
    e.preventDefault();
    items[to].focus();
  } else if (e.key === 'Tab') {
    toggleMenu(false);
  }
};
menu.onclick = (e) => {
  const item = e.target.closest('[data-export]');
  if (!item) return;
  toggleMenu(false);
  $('#export').focus();
  withPending($('#export'), null, EXPORTS[item.dataset.export]);
};
document.addEventListener('pointerdown', (e) => {
  if (!menu.hidden && !e.target.closest('.menu-wrap')) toggleMenu(false);
});
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || menu.hidden) return;
  toggleMenu(false);
  $('#export').focus();
});

$('#settings-btn').onclick = () => openSettings(ctx);
$('#close-settings').onclick = () => $('#settings').close();

window.trace.onUpdate(async () => { if (await load()) requestRender(); });

// Un redimensionnement émet des dizaines d'événements par seconde ; chacun
// déclenchait un rendu complet avec régénération de tous les SVG. On coalesce
// sur une frame d'affichage : au plus un rendu par rafraîchissement écran.
let resizePending = false;
window.addEventListener('resize', () => {
  if (resizePending || !ctx.snap) return;
  resizePending = true;
  requestAnimationFrame(() => {
    resizePending = false;
    requestRender();
  });
});

(async () => {
  // Le catalogue AVANT le premier rendu : peindre puis corriger ferait
  // clignoter l'écran sur des clés brutes.
  initI18n(await window.trace.getStrings());
  applyStaticI18n();
  // `lang` pilote la césure et la ponctuation du navigateur : le laisser à
  // « fr » sur une page anglaise produit des espaces insécables avant les
  // deux-points là où l'anglais n'en veut pas.
  document.documentElement.lang = lang();
  if (await load()) render();
  setInterval(() => { if (ctx.snap && !ctx.snap.staleError) $('#updated').textContent = ago(ctx.snap.generatedAt); }, 5000);
})();
