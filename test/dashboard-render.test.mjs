// Le tableau de bord, monté pour de bon dans un DOM.
//
// Les autres tests couvrent les modules partagés et les catalogues ; aucun ne
// peignait un écran. Une exception dans `render()` vide la page sans qu'aucun
// test ne rougisse — le renderer la remonte au journal, où personne ne lit.
// Ce test monte `dashboard.js` sur un instantané de référence (`fixtures/`,
// anonymisé, au format exact que produit le cœur) et vérifie que les cartes
// se dessinent.
//
// Régénérer l'instantané quand la forme du JSON change :
//   cargo run -p trace-core --example dump -- snapshot
// puis anonymiser les noms de projets.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { JSDOM } from 'jsdom';

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8');
const html = read('../src/renderer/dashboard/index.html').replace(/<script[\s\S]*?<\/script>/g, '');

const INTL = { fr: 'fr-FR', en: 'en-US' };
let generation = 0;

/** Deux personnes et un service, au format exact de `team::TeamReport`. */
const teamReport = (over = {}) => ({
  month: '2026-12', months: ['2026-12', '2026-11'], partial: true, namesShown: false,
  budgetUSD: 100, costUSD: 200, tokens: 3000, people: 2, perPersonUSD: 90, overBudget: 1,
  members: [
    { rank: 1, label: null, kind: 'person', costUSD: 150, tokens: 2000, overBudget: true,
      models: ['Opus', 'Sonnet', 'Haiku'].map((label) => ({ label, tokens: 1, costUSD: 50 })) },
    { rank: 2, label: null, kind: 'person', costUSD: 30, tokens: null, overBudget: false, models: [] },
    { rank: 1, label: null, kind: 'service', costUSD: 20, tokens: 1000, overBudget: false, models: [] },
  ],
  sources: [{ id: 'claude-report', error: null, warning: null, refreshedAt: 1797681600000, ignored: false, costUSD: 200 }],
  ...over,
});
const teamOn = (s) => { s.config.team.enabled = true; };

const settle = (ms = 20) => new Promise((r) => setTimeout(r, ms));

/** Monte le tableau de bord et rend le document une fois le premier rendu fini. */
async function mount({ locale = 'fr', mutate = () => {}, trace = {} } = {}) {
  const snapshot = JSON.parse(read('./fixtures/snapshot.json'));
  mutate(snapshot);

  const dom = new JSDOM(html, { pretendToBeVisual: true, url: 'http://localhost/' });
  const { window } = dom;
  const errors = [];
  let signal = () => {};
  window.addEventListener('error', (e) => errors.push(e.message));

  window.trace = {
    getStrings: async () => ({
      locale,
      intlLocale: INTL[locale],
      strings: JSON.parse(read(`../src/i18n/${locale}.json`)),
    }),
    getSnapshot: async () => snapshot,
    getConfig: async () => snapshot.config,
    onUpdate: (cb) => { signal = cb; return () => {}; },
    refresh: async () => snapshot,
    exportCsv: async () => ({ ok: true, rows: 1, filePath: 'C:\\x\\a.csv' }),
    exportReport: async () => ({ ok: true, filePath: 'C:\\x\\r.md' }),
    setConfig: async () => ({}),
    setKey: async () => ({ ok: true }),
    openExternal: () => {},
    quit: () => {},
    exportHistory: async () => ({ ok: true, filePath: '/x/h.json' }),
    importHistory: async () => ({ ok: true, imported: { name: 'PC', requests: 3 } }),
    removeMachine: async () => ({ ok: true }),
    getTeam: async () => ({ ok: true, report: teamReport() }),
    ...trace,
  };

  // Le module lit ces globaux à l'import : on les pose avant, et on les retire
  // ensuite pour ne pas fuir d'un test à l'autre.
  const names = ['window', 'document', 'requestAnimationFrame', 'HTMLElement', 'Node'];
  const previous = Object.fromEntries(names.map((n) => [n, Object.getOwnPropertyDescriptor(globalThis, n)]));
  for (const n of names) {
    Object.defineProperty(globalThis, n, { value: n === 'window' ? window : window[n] ?? window.document, configurable: true, writable: true });
  }
  globalThis.document = window.document;
  globalThis.requestAnimationFrame = (cb) => setTimeout(cb, 0);
  // `dashboard.js` arme des minuteries longues (« à l'instant », messages,
  // relance pendant la lecture) : laissées vivantes, elles tiendraient le
  // processus ouvert ou se réveilleraient dans le test suivant, sans `document`.
  const realSetInterval = globalThis.setInterval;
  const realSetTimeout = globalThis.setTimeout;
  const timers = [];
  const track = (timer) => { timers.push(timer); return timer; };
  globalThis.setInterval = (...args) => track(realSetInterval(...args));
  globalThis.setTimeout = (cb, ms, ...args) => (ms >= 1000 ? track(realSetTimeout(cb, ms, ...args)) : realSetTimeout(cb, ms, ...args));

  // Une instance de module neuve par montage : `dashboard.js` garde son état.
  await import(`../src/renderer/dashboard/dashboard.js?mount=${++generation}`);
  for (let i = 0; i < 50 && !window.document.querySelector('#main').children.length; i++) {
    await new Promise((r) => setTimeout(r, 10));
  }
  // Jauges et graphique se dessinent dans une frame d'affichage : on la laisse
  // passer AVANT de rendre les globaux, sinon elle s'exécute sans `document`.
  await new Promise((r) => setTimeout(r, 30));

  const restore = () => {
    globalThis.setInterval = realSetInterval;
    globalThis.setTimeout = realSetTimeout;
    for (const timer of timers) clearTimeout(timer);
    for (const n of names) {
      if (previous[n]) Object.defineProperty(globalThis, n, previous[n]);
      else delete globalThis[n];
    }
    window.close();
  };
  const $ = (sel) => window.document.querySelector(sel);
  return {
    document: window.document, window, errors, restore, $,
    /** Ce que fait le cœur à chaque cycle : un signal, sans instantané. */
    signal: async () => { await signal(); await settle(); },
    click: async (sel) => { (typeof sel === 'string' ? $(sel) : sel).click(); await settle(); },
    key: (el, key) => el.dispatchEvent(new window.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })),
  };
}

test('le tableau de bord se peint : héros, cartes, aucune exception', async () => {
  const ui = await mount();
  try {
    assert.equal(ui.errors.length, 0, ui.errors.join(' | '));
    assert.equal(ui.document.querySelectorAll('#figures .fig').length, 4);
    assert.ok(ui.document.querySelectorAll('#gauges .win .bar svg').length >= 2, 'les jauges sont dans le héros');
    assert.ok(ui.document.querySelector('.chart-host svg .bar-seg'), 'le graphique est dessiné');
    const titles = [...ui.document.querySelectorAll('#main .card h2')].map((h) => h.textContent);
    assert.ok(titles.length >= 6, `cartes peintes : ${titles.join(', ')}`);
  } finally {
    ui.restore();
  }
});

test('la carte de budget affiche dépense, plafond et projection', async () => {
  const ui = await mount();
  try {
    const card = [...ui.document.querySelectorAll('#main .card')].find((c) =>
      c.querySelector('h2')?.textContent.startsWith('Budget mensuel'),
    );
    assert.ok(card, 'la carte de budget est peinte');
    assert.ok(card.querySelector('.budget-bar'));
    assert.ok(card.querySelector('.budget-mark'), 'le repère de projection est posé');
    assert.match(card.textContent, /sur \$200/);
    assert.match(card.textContent, /en fin de mois/);
  } finally {
    ui.restore();
  }
});

test('sans plafond fixé, aucune carte de budget', async () => {
  const ui = await mount({ mutate: (s) => (s.budget = null) });
  try {
    assert.equal(cardOf(ui, 'Budget mensuel'), undefined);
    assert.equal(ui.errors.length, 0, ui.errors.join(' | '));
  } finally {
    ui.restore();
  }
});

test('un dépassement se signale en couleur chaude, pas en gris', async () => {
  const ui = await mount({
    mutate: (s) => {
      s.budget.state = 'over';
      s.budget.percent = 130;
      s.budget.spentUSD = 260;
    },
  });
  try {
    assert.ok(ui.document.querySelector('.budget-fill.hot'));
    assert.match(ui.document.querySelector('.budget-line').textContent, /Budget dépassé/);
    // La barre ne déborde pas de sa piste.
    assert.equal(ui.document.querySelector('.budget-fill').style.width, '100%');
  } finally {
    ui.restore();
  }
});

test('les tableaux portent la variation contre la période précédente', async () => {
  const ui = await mount();
  try {
    const headers = [...ui.document.querySelectorAll('#main table th')].map((th) => th.textContent);
    assert.equal(headers.filter((h) => h === 'vs précédent').length, 2, 'modèles et projets');
    const cells = [...ui.document.querySelectorAll('#main td.num')].map((td) => td.textContent);
    assert.ok(cells.some((c) => c.includes('▲ 50 %')), 'hausse signalée');
    assert.ok(cells.some((c) => c.includes('▼ 50 %')), 'baisse signalée');
    assert.ok(cells.includes('nouveau'), 'un groupe sans homologue est « nouveau »');
  } finally {
    ui.restore();
  }
});

test('le tableau de bord se peint aussi en anglais', async () => {
  const ui = await mount({ locale: 'en' });
  try {
    assert.equal(ui.errors.length, 0, ui.errors.join(' | '));
    const titles = [...ui.document.querySelectorAll('#main .card h2')].map((h) => h.textContent);
    assert.ok(titles.some((t) => t.startsWith('Monthly budget')), titles.join(', '));
  } finally {
    ui.restore();
  }
});

test('un nom de projet hostile reste inerte dans le DOM', async () => {
  const ui = await mount({
    mutate: (s) => {
      s.report.byProject[0].key = '<img src=x onerror=alert(1)>';
    },
  });
  try {
    assert.equal(ui.document.querySelector('#main img[src="x"]'), null, 'aucun <img> injecté');
    assert.ok(ui.document.body.textContent.includes('<img src=x onerror=alert(1)>'), 'affiché comme texte');
  } finally {
    ui.restore();
  }
});

// ---------------------------------------------------------------------------
// Période
// ---------------------------------------------------------------------------

test('la période choisie survit au rafraîchissement de fond et au bouton Actualiser', async () => {
  const asked = [];
  const snapshot = JSON.parse(read('./fixtures/snapshot.json'));
  const answer = (kind) => async (o) => { asked.push([kind, o?.days]); return snapshot; };
  const ui = await mount({ trace: { getSnapshot: answer('lecture'), refresh: answer('relevé') } });
  try {
    await ui.click('[data-days="7"]');
    await ui.signal();
    await ui.click('#refresh');
    assert.deepEqual(asked, [['lecture', 30], ['lecture', 7], ['lecture', 7], ['relevé', 7]]);
    assert.equal(ui.$('[data-days="7"]').getAttribute('aria-pressed'), 'true');
  } finally {
    ui.restore();
  }
});

test('une réponse lente ne recouvre pas la période demandée ensuite', async () => {
  const base = JSON.parse(read('./fixtures/snapshot.json'));
  const of = (requests) => { const s = structuredClone(base); s.report.totals.requests = requests; return s; };
  const ui = await mount({
    trace: {
      getSnapshot: async ({ days }) => {
        if (days === 'all') await settle(60);
        return of(days === 'all' ? 999 : 7);
      },
    },
  });
  try {
    ui.$('[data-days="all"]').click();
    ui.$('[data-days="7"]').click();
    await settle(100);
    assert.match(ui.$('#figures').textContent, /7 requêtes/);
    assert.doesNotMatch(ui.$('#figures').textContent, /999/);
  } finally {
    ui.restore();
  }
});

// ---------------------------------------------------------------------------
// Jauges et calibrage
// ---------------------------------------------------------------------------

const unscaled = (s) => Object.assign(s.gauges[0], {
  percent: null, limit: null, limitSource: null, calibratable: true, projection: null,
});

test('une jauge sans échelle ne dessine pas de barre et propose de la définir', async () => {
  const ui = await mount({ mutate: unscaled });
  try {
    const row = ui.$('[data-gauge="anthropic-five_hour"]');
    assert.equal(row.querySelector('.bar'), null, 'une barre vide se lirait 0 %');
    assert.match(row.textContent, /consommés/);
    assert.doesNotMatch(row.textContent, /%/);
    assert.equal(row.querySelector('.calib').textContent, 'Définir l’échelle');
  } finally {
    ui.restore();
  }
});

test('un calibrage réussi ferme le formulaire et relit la jauge', async () => {
  const snapshot = JSON.parse(read('./fixtures/snapshot.json'));
  unscaled(snapshot);
  const calls = [];
  const ui = await mount({
    trace: {
      getSnapshot: async () => structuredClone(snapshot),
      calibrate: async (id, percent) => {
        calls.push([id, percent]);
        Object.assign(snapshot.gauges[0], { percent: 72, limitSource: 'user' });
        return { ok: true };
      },
    },
  });
  try {
    await ui.click('.calib');
    const input = ui.$('.calib-form input');
    input.value = '72';
    // Un cycle passe pendant la saisie : elle doit y survivre.
    await ui.signal();
    assert.equal(ui.$('.calib-form input'), input, 'la saisie n’est pas effacée');

    ui.$('.calib-form').dispatchEvent(new ui.window.Event('submit', { cancelable: true }));
    await settle();
    assert.deepEqual(calls, [['anthropic-five_hour', 72]]);
    assert.equal(ui.$('.calib-form'), null, 'formulaire fermé');
    assert.match(ui.$('[data-gauge="anthropic-five_hour"] .val').textContent, /72/);
  } finally {
    ui.restore();
  }
});

test('un calibrage refusé garde le formulaire et dit pourquoi', async () => {
  const ui = await mount({ mutate: unscaled, trace: { calibrate: async () => ({ ok: false, error: 'rien de mesuré' }) } });
  try {
    await ui.click('.calib');
    ui.$('.calib-form input').value = '50';
    ui.$('.calib-form').dispatchEvent(new ui.window.Event('submit', { cancelable: true }));
    await settle();
    assert.equal(ui.$('.calib-msg').textContent, 'rien de mesuré');
  } finally {
    ui.restore();
  }
});

// ---------------------------------------------------------------------------
// Menu d'export
// ---------------------------------------------------------------------------

test('le menu d’export se parcourt au clavier et exporte la période affichée', async () => {
  const exported = [];
  const ui = await mount({
    trace: { exportReport: async (o) => { exported.push(o); return { ok: true, filePath: '/x/r.md' }; } },
  });
  try {
    const button = ui.$('#export');
    const menu = ui.$('#export-menu');
    button.focus();
    ui.key(button, 'ArrowDown');
    assert.equal(menu.hidden, false);
    assert.equal(button.getAttribute('aria-expanded'), 'true');
    assert.equal(ui.document.activeElement.dataset.export, 'csv');

    // Un rafraîchissement de fond ne ferme pas un menu ouvert.
    await ui.signal();
    assert.equal(menu.hidden, false);
    assert.equal(ui.document.activeElement.dataset.export, 'csv');

    ui.key(ui.document.activeElement, 'Escape');
    assert.equal(menu.hidden, true);
    assert.equal(ui.document.activeElement, button, 'le focus revient au bouton');

    ui.key(button, 'ArrowUp');
    assert.equal(ui.document.activeElement.dataset.export, 'report');
    await ui.click(ui.document.activeElement);
    assert.deepEqual(exported, [{ days: 30 }]);
    assert.match(ui.$('#toast').textContent, /r\.md/);
    assert.equal(button.disabled, false);
  } finally {
    ui.restore();
  }
});

// ---------------------------------------------------------------------------
// Graphique
// ---------------------------------------------------------------------------

test('l’infobulle s’ouvre au clavier et survit à un rafraîchissement', async () => {
  const ui = await mount();
  try {
    const host = ui.$('.chart-host');
    host.focus();
    ui.key(host, 'End');
    const text = ui.$('.tip').textContent;
    assert.equal(ui.$('.tip').hidden, false);
    assert.ok(text.length > 0);

    await ui.signal();
    assert.notEqual(ui.$('.chart-host'), host, 'le graphique a bien été refait');
    assert.equal(ui.$('.tip').hidden, false);
    assert.equal(ui.$('.tip').textContent, text);
    assert.equal(ui.document.activeElement, ui.$('.chart-host'));

    ui.key(ui.$('.chart-host'), 'Escape');
    assert.equal(ui.$('.tip').hidden, true);
  } finally {
    ui.restore();
  }
});

test('les barres se ventilent par modèle, avec légende et échelle', async () => {
  const ui = await mount();
  try {
    assert.ok(ui.document.querySelectorAll('.chart-legend span').length >= 2);
    assert.ok(ui.document.querySelectorAll('.chart-host .tick').length >= 4);
    const fills = new Set([...ui.document.querySelectorAll('.bar-seg')].map((r) => r.getAttribute('fill')));
    assert.deepEqual([...fills], ['var(--tokens)'], 'une seule teinte : celle de la grandeur');
    await ui.click('[data-keep="seg-cost"]');
    assert.equal(ui.$('.bar-seg').getAttribute('fill'), 'var(--cost)');
  } finally {
    ui.restore();
  }
});

// ---------------------------------------------------------------------------
// Abonnement, sous-agents, états
// ---------------------------------------------------------------------------

const cardOf = (ui, title) => [...ui.document.querySelectorAll('#main .card')]
  .find((c) => c.querySelector('h2')?.textContent.startsWith(title));

test('la carte d’abonnement donne le rapport, le seuil et la projection', async () => {
  const ui = await mount();
  try {
    const card = cardOf(ui, 'Rentabilité');
    assert.match(card.textContent, /× 1,2/);
    assert.match(card.textContent, /pour \$100/);
    assert.match(card.textContent, /Rentabilisé depuis le/);
    assert.match(card.textContent, /Fin de mois au même rythme/);
    assert.ok(card.querySelector('.budget-mark'));
  } finally {
    ui.restore();
  }
});

test('un abonnement qui ne sera pas rentabilisé ne promet aucune date', async () => {
  const ui = await mount({
    mutate: (s) => Object.assign(s.subscriptions[0], { ratio: 0.2, apiEquivalentUSD: 20, breakEvenAt: null, projectedUSD: 40 }),
  });
  try {
    const text = cardOf(ui, 'Rentabilité').textContent;
    assert.match(text, /Pas rentabilisé ce mois-ci/);
    assert.doesNotMatch(text, /Rentabilisé (depuis|vers)/);
  } finally {
    ui.restore();
  }
});

test('sans abonnement réglé, aucune carte', async () => {
  const ui = await mount({ mutate: (s) => (s.subscriptions = []) });
  try {
    assert.equal(cardOf(ui, 'Rentabilité'), undefined);
  } finally {
    ui.restore();
  }
});

test('les réglages envoient les abonnements, et null quand le champ est vide', async () => {
  let patch;
  const ui = await mount({ trace: { setConfig: async (p) => { patch = p; return {}; } } });
  try {
    // jsdom ne connaît pas les dialogues modaux.
    ui.$('#settings').showModal = () => {};
    ui.$('#settings').close = () => {};
    await ui.click('#settings-btn');
    assert.equal(ui.$('#sub-a').value, '100');
    ui.$('#sub-a').value = '';
    ui.$('#sub-o').value = '20';
    await ui.click('#save-settings');
    assert.deepEqual(patch.subscriptions, { anthropic: null, openai: 20 });
  } finally {
    ui.restore();
  }
});

/** Ouvre les réglages : jsdom ne connaît pas les dialogues modaux. */
async function openSettingsIn(ui) {
  const state = { closed: false };
  ui.$('#settings').showModal = () => {};
  ui.$('#settings').close = () => { state.closed = true; };
  await ui.click('#settings-btn');
  return state;
}

test('des réglages refusés se disent, sans fermer la fenêtre', async () => {
  const ui = await mount({ trace: { setConfig: async () => ({ error: 'disque plein' }) } });
  try {
    const dialog = await openSettingsIn(ui);
    await ui.click('#save-settings');
    assert.equal(dialog.closed, false);
    assert.match(ui.$('#toast').textContent, /disque plein/);
  } finally {
    ui.restore();
  }
});

test('une durée à virgule est arrondie : le cœur n’accepte que des entiers', async () => {
  let patch = null;
  const ui = await mount({ trace: { setConfig: async (p) => { patch = p; return {}; } } });
  try {
    await openSettingsIn(ui);
    ui.$('#interval').value = '30.4';
    ui.$('#compact').value = '90.6';
    await ui.click('#save-settings');
    assert.equal(patch.refreshIntervalSec, 30);
    assert.equal(patch.compactAfterDays, 91);
  } finally {
    ui.restore();
  }
});

test('effacer une clé ne la dit pas enregistrée', async () => {
  const ui = await mount({ mutate: (s) => { s.config.hasKeys = { anthropic: true }; } });
  try {
    await openSettingsIn(ui);
    assert.match(ui.$('#ak').placeholder, /enregistrée/);
    await ui.click('#save-ak');
    assert.equal(ui.$('#ak').placeholder, 'sk-ant-admin…');
    assert.equal(ui.$('#ak-msg').textContent, 'Clé effacée.');
  } finally {
    ui.restore();
  }
});

test('un coût inconnu se lit « — », jamais zéro', async () => {
  const ui = await mount({
    mutate: (s) => {
      Object.assign(s.report.totals, { costUSD: 0, costUnknown: true });
      Object.assign(s.report.byProject[0], { key: 'sans-tarif', costUSD: 0, costUnknown: true });
    },
  });
  try {
    assert.equal(ui.$('#figures .m-cost .v .num').textContent, '—');
    const row = [...ui.document.querySelectorAll('#main tr')].find((r) => r.textContent.includes('sans-tarif'));
    assert.equal(row.querySelector('.c-cost').textContent, '—');
  } finally {
    ui.restore();
  }
});

test('la part des sous-agents se lit dans la nature des tokens', async () => {
  const ui = await mount();
  try {
    const text = cardOf(ui, 'Nature des tokens').querySelector('.subagents').textContent;
    assert.match(text, /6,0 % des tokens de Claude Code/);
    assert.match(text, /65 requêtes/);
  } finally {
    ui.restore();
  }
});

test('avant la première lecture, l’écran dit « lecture en cours »', async () => {
  const ui = await mount({ mutate: (s) => { s.loading = true; s.gauges = []; s.report.eventCount = 0; } });
  try {
    assert.match(ui.$('#main').textContent, /Lecture en cours/);
    assert.equal(ui.$('#figures').hidden, true, 'pas de zéros qui se liraient comme une mesure');
  } finally {
    ui.restore();
  }
});

test('l’annonce de version s’affiche, s’ouvre et se masque', async () => {
  const opened = [];
  const ui = await mount({
    mutate: (s) => (s.update = { version: '9.9.9', url: 'https://github.com/x', notes: null }),
    trace: { openExternal: (u) => opened.push(u) },
  });
  try {
    assert.equal(ui.$('#update').hidden, false);
    assert.match(ui.$('#update-text').textContent, /9\.9\.9/);
    await ui.click('#update-open');
    assert.deepEqual(opened, ['https://github.com/x']);
    await ui.click('#update-dismiss');
    await ui.signal();
    assert.equal(ui.$('#update').hidden, true, 'masquée pour de bon');
  } finally {
    ui.restore();
  }
});

// ---------------------------------------------------------------------------
// Tarifs et postes
// ---------------------------------------------------------------------------

test('la date des tarifs est affichée, et leur âge quand il compte', async () => {
  const fresh = await mount();
  try {
    assert.match(fresh.$('.prices-note').textContent, /19 décembre 2026/);
    assert.equal(fresh.$('.prices-note .c-hot'), null);
  } finally {
    fresh.restore();
  }
  const old = await mount({ mutate: (s) => { s.prices = { ...s.prices, ageDays: 75, stale: true }; } });
  try {
    assert.match(old.$('.prices-note .c-hot').textContent, /75 jours/);
  } finally {
    old.restore();
  }
});

const HERE = { id: null, name: 'Mac', exportedAt: null, tokens: 10, requests: 1, costUSD: 1, costUnknown: false, gramsCO2e: 1 };
const OTHER = { ...HERE, id: 'ab'.repeat(16), name: '<b>PC</b>', exportedAt: Date.UTC(2026, 11, 1) };

test('la carte des postes n’existe qu’après un import', async () => {
  const alone = await mount();
  try {
    assert.equal(cardOf(alone, 'Par poste'), undefined);
  } finally {
    alone.restore();
  }
  const both = await mount({ mutate: (s) => { s.machines = [HERE, OTHER]; } });
  try {
    const card = cardOf(both, 'Par poste');
    assert.equal(card.querySelectorAll('tbody tr').length, 2);
    assert.match(card.textContent, /<b>PC<\/b>/, 'un nom venu d’un fichier reste du texte');
  } finally {
    both.restore();
  }
});

test('retirer un poste demande confirmation, puis le fait disparaître', async () => {
  const removed = [];
  let shot;
  const ui = await mount({
    mutate: (s) => { s.machines = [HERE, OTHER]; shot = s; },
    trace: { removeMachine: async (id) => { removed.push(id); shot.machines = []; return { ok: true }; } },
  });
  try {
    ui.window.HTMLDialogElement.prototype.showModal ??= function () { this.open = true; };
    await ui.click('#settings-btn');
    const drop = () => ui.$('.machine button');
    await ui.click(drop());
    assert.deepEqual(removed, [], 'le premier clic ne retire rien');
    await ui.signal();
    assert.equal(drop().textContent, 'Confirmer le retrait', 'un cycle de fond n’efface pas la demande');
    await ui.click(drop());
    assert.deepEqual(removed, [OTHER.id]);
    assert.equal(drop(), null);
    assert.equal(cardOf(ui, 'Par poste'), undefined);
  } finally {
    ui.restore();
  }
});

test('un import refusé dit pourquoi', async () => {
  const sent = [];
  const ui = await mount({
    trace: { importHistory: async (text) => { sent.push(text); return { ok: false, error: 'fichier illisible' }; } },
  });
  try {
    ui.window.HTMLDialogElement.prototype.showModal ??= function () { this.open = true; };
    await ui.click('#settings-btn');
    const input = ui.$('#machines-file');
    Object.defineProperty(input, 'files', { value: [{ text: async () => '{}' }] });
    input.dispatchEvent(new ui.window.Event('change'));
    await settle();
    assert.deepEqual(sent, ['{}']);
    assert.equal(ui.$('#machines-msg').textContent, 'fichier illisible');
    assert.ok(ui.$('#machines-msg').classList.contains('c-hot'));
  } finally {
    ui.restore();
  }
});

test('la vue Équipe n’existe pas tant qu’elle n’est pas activée', async () => {
  const asked = [];
  const ui = await mount({ trace: { getTeam: async (m) => { asked.push(m); return { ok: true, report: teamReport() }; } } });
  try {
    assert.equal(ui.$('#view-seg').hidden, true);
    await ui.signal();
    assert.deepEqual(asked, [], 'aucun fournisseur interrogé');
  } finally {
    ui.restore();
  }
});

test('la vue Équipe remplace celle du poste, et lui rend la main', async () => {
  const ui = await mount({ mutate: teamOn });
  try {
    await ui.click('[data-view="team"]');
    assert.equal(ui.$('#main').hidden, true);
    assert.equal(ui.$('#range-seg').hidden, true);
    const text = ui.$('#team').textContent;
    for (const s of ['Personne 1', 'Personne 2', 'Service 1', 'Hors personnes', 'au-dessus du plafond', 'Opus, Sonnet +1', 'Noms masqués']) {
      assert.ok(text.includes(s), `${s} manque`);
    }
    assert.equal(ui.$('#team-month').value, '2026-12');
    await ui.signal();
    assert.equal(ui.$('#team').hidden, false, 'un cycle de fond ne change pas de vue');
    await ui.click('[data-view="mine"]');
    assert.equal(ui.$('#team').hidden, true);
    assert.ok(ui.$('#main .card'));
    assert.equal(ui.errors.length, 0, ui.errors.join(' | '));
  } finally {
    ui.restore();
  }
});

test('un nom affiché est échappé, et une source en échec se dit à côté du total', async () => {
  const report = teamReport({ namesShown: true });
  report.members[0].label = '<img src=x>';
  report.sources[0].error = 'Anthropic 403';
  const ui = await mount({ mutate: teamOn, trace: { getTeam: async () => ({ ok: true, report }) } });
  try {
    await ui.click('[data-view="team"]');
    assert.equal(ui.$('#team img'), null);
    assert.ok(ui.$('#team').textContent.includes('<img src=x>'));
    assert.ok(ui.$('#team').textContent.includes('Total incomplet'));
    assert.ok(ui.$('#team').textContent.includes('Anthropic 403'));
  } finally {
    ui.restore();
  }
});

test('changer de mois interroge ce mois, et l’import s’y rattache', async () => {
  const asked = [];
  const sent = [];
  const ui = await mount({
    mutate: teamOn,
    trace: {
      getTeam: async (month) => { asked.push(month); return { ok: true, report: teamReport({ month: month || '2026-12' }) }; },
      importTeamReport: async (...args) => { sent.push(args); return { ok: true, people: 2 }; },
    },
  });
  try {
    await ui.click('[data-view="team"]');
    const month = ui.$('#team-month');
    month.value = '2026-11';
    month.dispatchEvent(new ui.window.Event('change'));
    await settle();
    assert.deepEqual(asked, [null, '2026-11']);
    const input = ui.$('#team-file');
    Object.defineProperty(input, 'files', { value: [{ text: async () => 'csv' }] });
    input.dispatchEvent(new ui.window.Event('change'));
    await settle();
    assert.deepEqual(sent, [['2026-11', 'csv']]);
  } finally {
    ui.restore();
  }
});
