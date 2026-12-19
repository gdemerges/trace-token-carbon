//! L'état partagé de l'application : la configuration, l'index et le dernier
//! relevé, derrière un verrou.
//!
//! Le cœur est synchrone et rapide — 0,23 s sur 186 Mo de journaux — donc un
//! `Mutex` suffit largement, et évite toute la complexité d'un état
//! asynchrone pour une opération qui a lieu une fois par minute.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use trace_core::alerts::{self, Fired, Notification};
use trace_core::core::{self, Snapshot, SnapshotOptions, State as CoreState};
use trace_core::history;
use trace_core::store::{self, Config, Index};
use trace_core::team::{self, SourceData, TeamReport};
use trace_core::update::Update;

/// Au-delà, un mois déjà lu est redemandé aux fournisseurs, qui ne l'actualisent
/// de toute façon que toutes les quelques heures.
const TEAM_TTL_MS: i64 = 15 * 60_000;

pub struct AppState {
    inner: Mutex<CoreState>,
    /// Ce qui a déjà été notifié, par fenêtre. Le franchissement d'un seuil
    /// est un événement, pas un état : sans cette mémoire, la notification se
    /// répéterait à chaque cycle.
    fired: Mutex<Fired>,
    /// La même mémoire pour le budget, à part : `alerts::evaluate` élague
    /// tout ce qui n'est pas une fenêtre de jauge vivante.
    budget_fired: Mutex<Fired>,
    shortcut_registered: AtomicBool,
    /// Un seul rafraîchissement à la fois : le bouton et la boucle partiraient
    /// sinon du même index pour s'écraser l'un l'autre.
    refreshing: Mutex<()>,
    /// Une seule modification des réglages à la fois, pour la même raison.
    configuring: Mutex<()>,
    /// La version plus récente trouvée, s'il y en a une.
    update: Mutex<Option<Update>>,
    /// Les mois lus par la vue Équipe et l'heure de leur lecture. En mémoire
    /// seulement : ce sont les données d'autres personnes.
    team: Mutex<HashMap<String, (i64, Vec<SourceData>)>>,
}

/// Les clés dont dépend la vue Équipe : en changer périme ce qu'elle a lu.
fn team_keys(c: &Config) -> [Option<&str>; 3] {
    ["anthropic", "analytics", "openai"].map(|p| c.admin_key(p))
}

/// Fixe la langue du cœur, « auto » suivant celle du système.
fn apply_locale(setting: &str) {
    use trace_core::i18n;
    let system = sys_locale::get_locale();
    i18n::set_locale(i18n::resolve_locale(Some(setting), system.as_deref()));
}

impl AppState {
    /// Premier chargement : on se déclare propriétaire de l'index, puis on
    /// reprend ce qu'il contient. Les sources et le réseau attendent la boucle
    /// de rafraîchissement : ici, on est sur le fil de l'interface.
    pub fn boot() -> Self {
        let config = store::load_config();
        apply_locale(&config.locale);
        store::claim_ownership(trace_core::util::now_ms());
        AppState {
            inner: Mutex::new(core::load(config)),
            fired: Mutex::new(Fired::new()),
            budget_fired: Mutex::new(Fired::new()),
            shortcut_registered: AtomicBool::new(false),
            refreshing: Mutex::new(()),
            configuring: Mutex::new(()),
            update: Mutex::new(None),
            team: Mutex::new(HashMap::new()),
        }
    }

    /// `force` : demande explicite, qui court-circuite la cadence réseau.
    pub fn refresh(&self, force: bool) {
        let _one = self.refreshing.lock().unwrap_or_else(|e| e.into_inner());
        // Une copie, et non l'original : si la collecte échouait en route,
        // l'état en place resterait entier.
        let (config, index) = {
            let Ok(s) = self.inner.lock() else { return };
            (s.config.clone(), s.index.clone())
        };
        // On rafraîchit la marque de propriété à chaque cycle : c'est elle qui
        // dit aux autres processus que nous sommes toujours là.
        store::claim_ownership(trace_core::util::now_ms());
        let mut next = core::refresh_from(index, config, true, force);
        if let Ok(mut s) = self.inner.lock() {
            // Les réglages ont pu changer pendant la collecte, qui attend le
            // réseau : ceux du moment l'emportent sur ceux du départ.
            next.config = s.config.clone();
            *s = next;
        }
    }

    /// Les notifications à émettre pour l'instantané donné, l'état des seuils
    /// étant mis à jour au passage. Appelée après chaque rafraîchissement,
    /// jamais depuis l'interface : une alerte se décide sur l'état du cœur.
    /// Prend l'instantané déjà calculé par l'appelant plutôt que d'en
    /// recalculer un second : les deux se font dans le même cycle.
    pub fn pending_alerts(&self, snap: &Snapshot) -> Vec<Notification> {
        let config = self.config();
        let mut fired = self.fired.lock().unwrap_or_else(|e| e.into_inner());
        let out = alerts::evaluate(&snap.gauges, &config, &fired, trace_core::util::now_ms());
        *fired = out.state;
        let mut notifications = out.notifications;

        let mut budget_fired = self.budget_fired.lock().unwrap_or_else(|e| e.into_inner());
        let budget = alerts::evaluate_budget(snap.budget.as_ref(), &config, &budget_fired);
        *budget_fired = budget.state;
        notifications.extend(budget.notifications);
        notifications
    }

    pub fn snapshot(&self, opts: &SnapshotOptions) -> Snapshot {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        core::snapshot(&s, opts)
    }

    pub fn config(&self) -> Config {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.config.clone()
    }

    /// Applique une modification partielle venue de l'interface.
    ///
    /// On fusionne dans le JSON de la configuration courante plutôt que de
    /// désérialiser le correctif seul : un correctif ne porte que les champs
    /// qui changent, et le désérialiser directement remettrait tous les autres
    /// à leur défaut.
    pub fn patch_config(&self, mut patch: serde_json::Value) -> Result<Config, String> {
        let _one = self.configuring.lock().unwrap_or_else(|e| e.into_inner());
        let current = self.config();
        // Une clé ne passe JAMAIS par ici : elle irait dans `config.json`.
        // La seule voie est `set_key`, qui l'envoie au trousseau.
        if let Some(p) = patch.as_object_mut() {
            p.remove("anthropicAdminKey");
            p.remove("openaiAdminKey");
            p.remove("claudeAnalyticsKey");
        }
        let mut merged = serde_json::to_value(&current).map_err(|e| e.to_string())?;
        merge(&mut merged, &patch);
        let mut next: Config = serde_json::from_value(merged).map_err(|e| e.to_string())?;
        // Les clés ne sont pas sérialisées : sans ceci, changer la langue les
        // ferait disparaître de la mémoire jusqu'au redémarrage.
        next.carry_secrets_from(&current);
        store::save_config(&next).map_err(|e| e.to_string())?;
        apply_locale(&next.locale);
        if let Ok(mut s) = self.inner.lock() {
            s.config = next.clone();
        }
        Ok(next)
    }

    /// Enregistre ou efface une clé Admin, dans le trousseau et en mémoire.
    ///
    /// Un trousseau indisponible est une erreur remontée telle quelle :
    /// l'interface l'affiche, et la clé n'est écrite nulle part ailleurs.
    pub fn set_key(&self, provider: &str, value: Option<&str>) -> Result<(), String> {
        let _one = self.configuring.lock().unwrap_or_else(|e| e.into_inner());
        trace_core::secrets::set(provider, value)?;
        let stored = trace_core::secrets::get(provider);
        if let Ok(mut s) = self.inner.lock() {
            match provider {
                "anthropic" => s.config.anthropic_admin_key = stored,
                "openai" => s.config.openai_admin_key = stored,
                "analytics" => s.config.claude_analytics_key = stored,
                _ => {}
            }
        }
        self.team.lock().unwrap_or_else(|e| e.into_inner()).clear();
        Ok(())
    }

    /// Le mois demandé de la vue Équipe ; le mois en cours par défaut.
    ///
    /// Rien n'est lu tant que la vue n'est pas activée, ni en dehors d'elle :
    /// c'est l'ouvrir qui interroge les fournisseurs, pas la boucle.
    pub fn team(&self, month: Option<&str>, force: bool) -> Result<TeamReport, String> {
        let config = self.config();
        if !config.team.enabled {
            return Err(trace_core::i18n::t("team.error.disabled"));
        }
        let now = trace_core::util::now_ms();
        let month = match month {
            Some(m) => m.to_string(),
            None => team::months(now).into_iter().next().unwrap_or_default(),
        };
        let known = {
            let cache = self.team.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .get(&month)
                .filter(|(at, _)| !force && now - at < TEAM_TTL_MS)
                .map(|(_, d)| d.clone())
        };
        let data = match known {
            Some(d) => d,
            None => {
                let fresh = team::fetch(&config, &month, now)?;
                // Un échec n'est pas retenu : rouvrir la vue réessaie. Ni une
                // lecture faite avec une clé remplacée entre-temps.
                let current = self.config();
                if fresh
                    .iter()
                    .all(|s| s.error.is_none() && s.warning.is_none())
                    && team_keys(&current) == team_keys(&config)
                {
                    self.team
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(month.clone(), (now, fresh.clone()));
                }
                fresh
            }
        };
        let reports = team::load_reports()?;
        // Les réglages du moment : masquer les noms vaut tout de suite, même
        // si la lecture était partie avant.
        Ok(team::build(
            &month,
            &data,
            reports.get(&month),
            &self.config(),
            now,
        ))
    }

    pub fn team_import(&self, month: &str, text: &str) -> Result<usize, String> {
        let _one = self.configuring.lock().unwrap_or_else(|e| e.into_inner());
        team::import_report(month, text, trace_core::util::now_ms())
    }

    pub fn team_remove_report(&self, month: &str) -> Result<(), String> {
        let _one = self.configuring.lock().unwrap_or_else(|e| e.into_inner());
        team::remove_report(month)
    }

    pub fn calibrate(&self, gauge_id: &str, percent: f64) -> Result<(), String> {
        let _one = self.configuring.lock().unwrap_or_else(|e| e.into_inner());
        let next = {
            let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            core::calibrate(&s, gauge_id, percent)?
        };
        if let Ok(mut s) = self.inner.lock() {
            s.config = next;
        }
        Ok(())
    }

    /// L'historique de ce poste, pour qu'un autre l'importe.
    pub fn export_history(&self) -> Result<String, String> {
        let events = {
            let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            s.events.clone()
        };
        history::export(&events, trace_core::util::now_ms())
    }

    /// Modifie l'index hors d'un rafraîchissement. Sous le même verrou que lui :
    /// un cycle en cours repartirait sinon de l'ancien index et l'écraserait.
    fn edit_index<T>(
        &self,
        edit: impl FnOnce(&Index, &Config) -> Result<(Index, T), String>,
    ) -> Result<T, String> {
        let _one = self.refreshing.lock().unwrap_or_else(|e| e.into_inner());
        let (config, index) = {
            let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (s.config.clone(), s.index.clone())
        };
        store::claim_ownership(trace_core::util::now_ms());
        let (next, out) = edit(&index, &config)?;
        let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.set_index(next);
        Ok(out)
    }

    pub fn import_history(&self, text: &str) -> Result<history::Imported, String> {
        let now = trace_core::util::now_ms();
        self.edit_index(|index, config| history::import(index, config, text, now))
    }

    pub fn remove_machine(&self, id: &str) -> Result<(), String> {
        self.edit_index(|index, config| Ok((history::remove(index, config, id)?, ())))
    }

    /// L'export, construit sur la MÊME période que ce qui est affiché.
    ///
    /// Rend les données et l'annexe méthodologique SÉPARÉES : deux tables aux
    /// colonnes différentes dans un même CSV ne se lisent dans aucun tableur.
    pub fn export_csv(&self, opts: &SnapshotOptions) -> (String, String) {
        use trace_core::aggregate::{export_rows, methodology_rows, to_csv, Options};
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let snap = core::snapshot(&s, opts);
        let report_opts = Options {
            from: Some(snap.range.from),
            to: Some(snap.range.to),
            carbon: trace_core::carbon::Options {
                grid_key: Some(s.config.carbon.grid_key.clone()),
                pue: s.config.carbon.pue,
                ..Default::default()
            },
            model_overrides: Some(s.config.model_overrides.clone()),
        };
        let data = to_csv(&export_rows(&s.events, &report_opts));
        let method = to_csv(&methodology_rows(Some(&s.config.carbon.grid_key)));
        (data, method)
    }

    /// Le rapport carbone, sur la même période que l'écran.
    pub fn report_markdown(&self, opts: &SnapshotOptions) -> String {
        let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        trace_core::report_md::carbon_report(&core::snapshot(&s, opts))
    }

    pub fn set_update(&self, found: Update) {
        *self.update.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
    }

    pub fn update(&self) -> Option<Update> {
        self.update
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_shortcut_registered(&self, ok: bool) {
        self.shortcut_registered.store(ok, Ordering::Relaxed);
    }

    pub fn shortcut_registered(&self) -> bool {
        self.shortcut_registered.load(Ordering::Relaxed)
    }
}

/// Fusion récursive : un objet se fusionne champ à champ, tout le reste
/// remplace. C'est ce que fait l'étalement d'objets côté JS.
fn merge(target: &mut serde_json::Value, patch: &serde_json::Value) {
    match (target, patch) {
        (serde_json::Value::Object(t), serde_json::Value::Object(p)) => {
            for (k, v) in p {
                merge(t.entry(k.clone()).or_insert(serde_json::Value::Null), v);
            }
        }
        (t, p) => *t = p.clone(),
    }
}
