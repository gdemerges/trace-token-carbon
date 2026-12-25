import { nf, esc } from '../shared/format.js';
import { initI18n, applyStaticI18n, t, lang } from '../shared/i18n.js';
import { $ } from './dom.js';
import { toast, withPending } from './feedback.js';
import { importedOn } from './cards/machines.js';

/**
 * Liste des mix, dérivée du registre plutôt que recopiée : la version en dur
 * était déjà désynchronisable en silence — ajouter une zone dans `factors.js`
 * ne la faisait pas apparaître ici, et changer une intensité laissait un
 * libellé faux dans le menu.
 */
const gridOptions = (ctx) =>
  Object.entries(ctx.snap.methodology.grids)
    .sort((a, b) => a[1].value - b[1].value)
    .map(([k, g]) => [k, `${g.label} — ${nf(g.value)} g/kWh`]);

/** La forme attendue d'une clé, tant qu'aucune n'est enregistrée. */
const KEY_HINT = { anthropic: 'sk-ant-admin…', openai: 'sk-admin-…', analytics: 'sk-ant-…' };

export async function openSettings(ctx) {
  const cfg = await window.trace.getConfig();
  const body = $('#settings-body');
  // eslint-disable-next-line no-unsanitized/property -- audité : balisage voulu du catalogue embarqué, paramètres numériques formatés
  body.innerHTML = `
    <div class="field">
      <label for="lang">${esc(t('set.language'))}</label>
      <div class="help">${esc(t('set.languageHelp'))}</div>
      <select id="lang">${[['auto', t('set.language.auto')], ['fr', t('set.language.fr')], ['en', t('set.language.en')]]
        .map(([k, l]) => `<option value="${k}" ${(cfg.locale || 'auto') === k ? 'selected' : ''}>${esc(l)}</option>`).join('')}</select>
    </div>
    <div class="field">
      <label for="sc">${esc(t('set.shortcut'))}</label>
      <div class="help">${esc(t('set.shortcutHelp'))}</div>
      <input type="text" id="sc" value="${esc(cfg.shortcut)}" />
      <div class="msg" id="sc-msg"></div>
    </div>
    <div class="field">
      <label class="switch"><input type="checkbox" id="alerts-on" ${(cfg.alerts || {}).enabled !== false ? 'checked' : ''} />
        ${esc(t('set.alerts'))}</label>
      <div class="help" style="margin-top:6px">${esc(t('set.alertsHelp'))}</div>
      <div class="row2" style="margin-top:6px">
        <input type="text" id="alerts-th" value="${esc(((cfg.alerts || {}).thresholds || [80, 95]).join(', '))}"
               aria-label="${esc(t('set.thresholdsAria'))}" placeholder="80, 95" />
        <span class="faint">${esc(t('set.thresholdsUnit'))}</span>
      </div>
      <label class="switch" style="margin-top:8px"><input type="checkbox" id="alerts-proj" ${(cfg.alerts || {}).projection !== false ? 'checked' : ''} />
        ${esc(t('set.projection'))}</label>
      <div class="help" style="margin-top:6px">${t('set.projectionHelp')}</div>
    </div>
    <div class="field">
      <label for="budget">${esc(t('set.budget'))}</label>
      <div class="help">${esc(t('set.budgetHelp'))}</div>
      <div class="row2"><input type="number" id="budget" min="0" step="1" value="${cfg.budgetMonthlyUsd > 0 ? cfg.budgetMonthlyUsd : ''}" placeholder="—" /><span class="faint">${esc(t('set.budgetUnit'))}</span></div>
    </div>
    <div class="field">
      <div class="pair">
        <div><label for="sub-a">${esc(t('set.subAnthropic'))}</label>
          <div class="row2"><input type="number" id="sub-a" min="0" step="1" value="${cfg.subscriptions?.anthropic > 0 ? cfg.subscriptions.anthropic : ''}" placeholder="—" /><span class="faint">${esc(t('set.budgetUnit'))}</span></div></div>
        <div><label for="sub-o">${esc(t('set.subOpenai'))}</label>
          <div class="row2"><input type="number" id="sub-o" min="0" step="1" value="${cfg.subscriptions?.openai > 0 ? cfg.subscriptions.openai : ''}" placeholder="—" /><span class="faint">${esc(t('set.budgetUnit'))}</span></div></div>
      </div>
      <div class="help" style="margin:7px 0 0">${esc(t('set.subHelp'))}</div>
    </div>
    <div class="field">
      <label for="grid">${esc(t('set.grid'))}</label>
      <div class="help">${esc(t('set.gridHelp'))}</div>
      <select id="grid">${gridOptions(ctx).map(([k, l]) => `<option value="${esc(k)}" ${(cfg.carbon || {}).gridKey === k ? 'selected' : ''}>${esc(l)}</option>`).join('')}</select>
    </div>
    <div class="field">
      <label for="tray">${esc(t('set.tray'))}</label>
      <select id="tray">
        ${[['session', t('set.trayMetric.session')], ['tokens', t('metric.tokens')], ['cost', t('metric.cost')], ['carbon', t('metric.carbon')]]
          .map(([k, l]) => `<option value="${k}" ${cfg.trayMetric === k ? 'selected' : ''}>${esc(l)}</option>`).join('')}
      </select>
    </div>
    <div class="field">
      <label for="interval">${esc(t('set.interval'))}</label>
      <div class="row2"><input type="number" id="interval" min="15" max="3600" value="${cfg.refreshIntervalSec}" /><span class="faint">${esc(t('set.seconds'))}</span></div>
    </div>
    <div class="field">
      <label for="compact">${esc(t('set.compact'))}</label>
      <div class="help">${esc(t('set.compactHelp'))}</div>
      <div class="row2"><input type="number" id="compact" min="0" max="1095" value="${Number(cfg.compactAfterDays) || 0}" /><span class="faint">${esc(t('set.days'))}</span></div>
    </div>
    <div class="field" id="machines-field">
      <label>${esc(t('set.machines'))}</label>
      <div class="help">${esc(t('set.machinesHelp'))}</div>
      <div id="machines-list"></div>
      <div class="machine-actions">
        <button type="button" class="btn" id="machines-export">${esc(t('set.machinesExport'))}</button>
        <button type="button" class="btn" id="machines-import">${esc(t('set.machinesImport'))}</button>
        <input type="file" id="machines-file" accept=".json,application/json" hidden />
      </div>
      <div class="msg" id="machines-msg" role="status"></div>
    </div>
    <div class="field">
      <label class="switch"><input type="checkbox" id="login" ${cfg.launchAtLogin ? 'checked' : ''} /> ${esc(t('set.launch'))}</label>
    </div>
    <div class="field">
      <label class="switch"><input type="checkbox" id="updates" ${cfg.checkUpdates !== false ? 'checked' : ''} />
        ${esc(t('set.updates'))}</label>
      <div class="help" style="margin-top:6px">${esc(t('set.updatesHelp'))}</div>
    </div>
    <div class="field" id="team-field">
      <label class="switch"><input type="checkbox" id="team-on" ${cfg.team?.enabled ? 'checked' : ''} /> ${esc(t('set.team'))}</label>
      <div class="help" style="margin-top:6px">${esc(t('set.teamHelp'))}</div>
      <label class="switch" style="margin-top:8px"><input type="checkbox" id="team-names" ${cfg.team?.showNames ? 'checked' : ''} /> ${esc(t('set.teamNames'))}</label>
      <div class="help" style="margin-top:6px">${esc(t('set.teamNamesHelp'))}</div>
      <label for="team-budget" style="margin-top:8px">${esc(t('set.teamBudget'))}</label>
      <div class="row2"><input type="number" id="team-budget" min="0" step="1" value="${cfg.team?.budgetUsd > 0 ? Number(cfg.team.budgetUsd) : ''}" placeholder="—" /><span class="faint">${esc(t('set.budgetUnit'))}</span></div>
    </div>
    <div class="field">
      <label for="ak">${esc(t('set.anthropicKey'))}</label>
      <div class="help">${esc(t('set.anthropicKeyHelp'))}
        ${cfg.encryptionAvailable ? esc(t('set.keychainOk')) : `<strong class="c-hot">${esc(t('set.keychainKo'))}</strong>`}</div>
      <div class="row2"><input type="password" id="ak" placeholder="${esc(cfg.hasKeys?.anthropic ? t('set.keyStored') : KEY_HINT.anthropic)}" />
        <button class="btn" id="save-ak">${esc(t('ui.save'))}</button></div>
      <div class="msg" id="ak-msg"></div>
    </div>
    <div class="field">
      <label for="ok">${esc(t('set.openaiKey'))}</label>
      <div class="help">${esc(t('set.openaiKeyHelp'))}</div>
      <div class="row2"><input type="password" id="ok" placeholder="${esc(cfg.hasKeys?.openai ? t('set.keyStored') : KEY_HINT.openai)}" />
        <button class="btn" id="save-ok">${esc(t('ui.save'))}</button></div>
      <div class="msg" id="ok-msg"></div>
    </div>
    <div class="field">
      <label for="ek">${esc(t('set.analyticsKey'))}</label>
      <div class="help">${esc(t('set.analyticsKeyHelp'))}</div>
      <div class="row2"><input type="password" id="ek" placeholder="${esc(cfg.hasKeys?.analytics ? t('set.keyStored') : KEY_HINT.analytics)}" />
        <button class="btn" id="save-ek">${esc(t('ui.save'))}</button></div>
      <div class="msg" id="ek-msg"></div>
    </div>
    <div class="field" style="display:flex;gap:8px">
      <button class="btn primary" id="save-settings">${esc(t('ui.apply'))}</button>
      <span class="spacer" style="margin-left:auto"></span>
      <button class="btn" id="quit">${esc(t('ui.quit'))}</button>
    </div>`;

  const saveKey = (btn, provider, inputId, msgId) =>
    withPending(btn, t('ui.sending'), async () => {
      const input = document.getElementById(inputId);
      const msg = document.getElementById(msgId);
      const value = input.value.trim() || null;
      const res = await window.trace.setKey(provider, value);
      msg.textContent = res.ok ? t(value ? 'set.keySaved' : 'set.keyErased') : res.error;
      msg.className = `msg ${res.ok ? 'c-carbon' : 'c-hot'}`;
      if (res.ok) {
        input.value = '';
        input.placeholder = value ? t('set.keyStored') : KEY_HINT[provider];
        ctx.reloadTeam();
      }
    });
  $('#save-ak').onclick = (e) => saveKey(e.currentTarget, 'anthropic', 'ak', 'ak-msg');
  $('#save-ok').onclick = (e) => saveKey(e.currentTarget, 'openai', 'ok', 'ok-msg');
  $('#save-ek').onclick = (e) => saveKey(e.currentTarget, 'analytics', 'ek', 'ek-msg');
  $('#quit').onclick = () => window.trace.quit();
  wireMachines(ctx);

  $('#save-settings').onclick = (e) =>
    withPending(e.currentTarget, t('ui.applying'), async () => {
      const amount = (sel) => (Number($(sel).value) > 0 ? Number($(sel).value) : null);
      const thresholds = $('#alerts-th').value.split(',')
        .map((v) => Number(v.trim()))
        .filter((v) => Number.isFinite(v) && v > 0 && v <= 100)
        .sort((a, b) => a - b);

      const res = await window.trace.setConfig({
        alerts: {
          enabled: $('#alerts-on').checked,
          thresholds: thresholds.length ? thresholds : [80, 95],
          projection: $('#alerts-proj').checked,
        },
        // Vide = rien de fixé : `null` efface la clé plutôt que d'en poser une à zéro.
        budgetMonthlyUsd: amount('#budget'),
        subscriptions: { anthropic: amount('#sub-a'), openai: amount('#sub-o') },
        team: { enabled: $('#team-on').checked, showNames: $('#team-names').checked, budgetUsd: amount('#team-budget') },
        locale: $('#lang').value,
        compactAfterDays: Math.max(0, Math.round(Number($('#compact').value)) || 0),
        checkUpdates: $('#updates').checked,
        shortcut: $('#sc').value.trim(),
        carbon: { ...(cfg.carbon || {}), gridKey: $('#grid').value },
        trayMetric: $('#tray').value,
        refreshIntervalSec: Math.max(0, Math.round(Number($('#interval').value))) || 60,
        launchAtLogin: $('#login').checked,
      });
      if (res?.error) {
        toast(t('set.saveFailed', { error: res.error }), 'error');
        return;
      }
      // Changer de langue change tout l'écran, jusqu'aux libellés calculés
      // par le cœur : on reprend le catalogue avant de repeindre. Et tout
      // réglage peut changer un chiffre (budget, mix, abonnement) : on relit
      // dans tous les cas, plutôt que d'attendre le prochain cycle.
      if ((cfg.locale || 'auto') !== $('#lang').value) {
        initI18n(await window.trace.getStrings());
        applyStaticI18n();
        document.documentElement.lang = lang();
      }
      if (await ctx.load()) ctx.requestRender();
      ctx.reloadTeam();

      // Un raccourci refusé — déjà pris par une autre application, ou de
      // syntaxe invalide — partait auparavant dans un `console.warn` que
      // personne ne lit, laissant un raccourci silencieusement inopérant.
      if (res && res.shortcutOk === false) {
        const msg = $('#sc-msg');
        msg.textContent = t('set.shortcutRefused');
        msg.className = 'msg c-hot';
        msg.scrollIntoView?.({ block: 'center' });
        return;
      }
      $('#settings').close();
      toast(t('ui.settingsApplied'));
    });

  $('#settings').showModal();
}

/**
 * Les postes importés. Chaque action s'applique aussitôt, sans attendre le
 * bouton « Appliquer » : elle touche à l'historique, pas aux réglages.
 */
function wireMachines(ctx) {
  const msg = $('#machines-msg');
  const say = (text, ok) => {
    msg.textContent = text;
    msg.className = `msg ${ok ? 'c-carbon' : 'c-hot'}`;
  };
  const reload = async () => { if (await ctx.load()) ctx.requestRender(); };

  let painted = null;
  const paint = () => {
    const list = $('#machines-list');
    const imported = (ctx.snap.machines || []).filter((m) => m.id);
    // Inchangée, la liste reste en place : un cycle de fond effacerait sinon
    // une confirmation en attente.
    const signature = JSON.stringify(imported.map((m) => [m.id, m.exportedAt]));
    if (!list || signature === painted) return;
    painted = signature;
    list.replaceChildren(...imported.map((m) => {
      const row = document.createElement('div');
      row.className = 'machine';
      const name = document.createElement('span');
      name.textContent = m.name;
      const when = document.createElement('span');
      when.className = 'faint';
      when.textContent = importedOn(m);
      const drop = document.createElement('button');
      drop.type = 'button';
      drop.className = 'btn';
      drop.textContent = t('set.machineRemove');
      // Deux clics : l'historique retiré n'existe peut-être plus ailleurs.
      let armed = false;
      drop.onclick = () => {
        if (!armed) {
          armed = true;
          drop.textContent = t('set.machineConfirm');
          drop.classList.add('c-hot');
          return;
        }
        withPending(drop, null, async () => {
          const res = await window.trace.removeMachine(m.id);
          say(res.ok ? t('set.machineRemoved', { name: m.name }) : res.error, res.ok);
          if (res.ok) await reload();
        });
      };
      row.append(name, when, drop);
      return row;
    }));
  };
  ctx.afterRender = paint;
  paint();

  $('#machines-export').onclick = (e) => withPending(e.currentTarget, null, async () => {
    const res = await window.trace.exportHistory();
    say(res.ok ? t('toast.historyExported', { file: res.filePath }) : res.error, res.ok);
  });

  const input = $('#machines-file');
  $('#machines-import').onclick = () => input.click();
  input.onchange = () => {
    const file = input.files[0];
    if (!file) return;
    withPending($('#machines-import'), null, async () => {
      const res = await window.trace.importHistory(await file.text());
      // Sans quoi rechoisir le même fichier n'émettrait aucun événement.
      input.value = '';
      say(res.ok ? t('set.machineImported', { name: res.imported.name, n: nf(res.imported.requests) }) : res.error, res.ok);
      if (res.ok) await reload();
    });
  };
}
