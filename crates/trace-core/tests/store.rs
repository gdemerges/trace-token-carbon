//! Persistance : configuration, index, compaction, propriété.
//!
//! Tous ces tests écrivent dans un répertoire jetable désigné par `TRACE_HOME`.
//! Ils tournent donc en série — la variable est globale au processus — d'où le
//! verrou partagé plutôt qu'un `#[test]` naïf par cas.

use std::sync::{Mutex, MutexGuard};
use trace_core::collectors::{Event, Quota};
use trace_core::store::{self, Config};
use trace_core::util::Tokens;

static SERIAL: Mutex<()> = Mutex::new(());

struct Sandbox {
    dir: std::path::PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("trace-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("TRACE_HOME", &dir);
        // Jamais le trousseau réel de la machine qui lance les tests.
        trace_core::secrets::use_memory_backend();
        store::reset_signature();
        Sandbox { dir, _guard: guard }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        std::env::remove_var("TRACE_HOME");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const DAY_MS: i64 = 86_400_000;

fn event(ts: i64, total: i64) -> Event {
    Event {
        ts,
        source: "claude-code".into(),
        model: "claude-sonnet-4-5".into(),
        project: Some("trace".into()),
        session: Some(format!("s-{ts}")),
        tokens: Tokens {
            input: total,
            total,
            ..Tokens::empty()
        },
        requests: 1,
        subagent: false,
        compacted: None,
        machine: None,
    }
}

fn index_with(events: Vec<Event>) -> store::Index {
    store::Index {
        version: 2,
        events,
        ..store::Index::default()
    }
}

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

#[test]
fn une_configuration_absente_rend_les_valeurs_par_defaut() {
    let _s = Sandbox::new("cfg-defaut");
    let c = store::load_config();
    assert_eq!(c.retention_days, 1095);
    assert_eq!(c.carbon.grid_key, "us-average");
    assert!(c.alerts.enabled);
}

#[test]
fn un_champ_absent_du_fichier_reprend_son_defaut() {
    let _s = Sandbox::new("cfg-partiel");
    // Une configuration écrite par une version antérieure n'a pas les champs
    // ajoutés depuis. Elle doit rester lisible, pas réinitialiser le reste.
    std::fs::write(
        store::config_path(),
        r#"{"shortcut":"Ctrl+Shift+Y","currency":"EUR"}"#,
    )
    .unwrap();
    let c = store::load_config();
    assert_eq!(c.shortcut, "Ctrl+Shift+Y");
    assert_eq!(c.currency, "EUR");
    assert_eq!(c.retention_days, 1095, "le reste garde ses défauts");
    assert!(c.check_updates);
}

#[test]
fn la_configuration_fait_l_aller_retour_sans_perte() {
    let _s = Sandbox::new("cfg-roundtrip");
    trace_core::secrets::set("anthropic", Some("sk-ant-admin-factice")).unwrap();
    let mut c = Config::default();
    c.carbon.pue = Some(1.15);
    c.alerts.thresholds = vec![50.0, 75.0, 90.0];
    store::save_config(&c).unwrap();

    let back = store::load_config();
    assert_eq!(
        back.anthropic_admin_key.as_deref(),
        Some("sk-ant-admin-factice"),
        "la clé revient du trousseau"
    );
    assert_eq!(back.carbon.pue, Some(1.15));
    assert_eq!(back.alerts.thresholds, vec![50.0, 75.0, 90.0]);
}

#[test]
fn une_cle_n_est_jamais_ecrite_dans_la_configuration() {
    let _s = Sandbox::new("cfg-cle-absente");
    let c = Config {
        anthropic_admin_key: Some("sk-ant-admin-secret".into()),
        openai_admin_key: Some("sk-admin-secret".into()),
        ..Config::default()
    };
    store::save_config(&c).unwrap();
    let text = std::fs::read_to_string(store::config_path()).unwrap();
    assert!(!text.contains("secret"), "aucune clé en clair : {text}");
}

#[test]
fn une_cle_en_clair_d_une_version_anterieure_passe_au_trousseau() {
    let _s = Sandbox::new("cfg-migration-cle");
    std::fs::write(
        store::config_path(),
        r#"{"anthropicAdminKey":"sk-ant-admin-ancienne","currency":"EUR"}"#,
    )
    .unwrap();

    let c = store::load_config();
    assert_eq!(
        c.anthropic_admin_key.as_deref(),
        Some("sk-ant-admin-ancienne")
    );
    assert_eq!(
        trace_core::secrets::get("anthropic").as_deref(),
        Some("sk-ant-admin-ancienne"),
        "la clé est désormais dans le trousseau"
    );
    let text = std::fs::read_to_string(store::config_path()).unwrap();
    assert!(!text.contains("sk-ant"), "et plus dans le fichier : {text}");
    assert!(
        text.contains("EUR"),
        "le reste de la configuration est gardé"
    );
}

#[test]
fn une_cle_reprise_survit_a_une_reconstruction_de_la_configuration() {
    let _s = Sandbox::new("cfg-carry");
    trace_core::secrets::set("openai", Some("sk-admin-x")).unwrap();
    let current = store::load_config();
    // Ce que fait un correctif venu de l'interface : repasser par le JSON.
    let mut rebuilt: Config =
        serde_json::from_value(serde_json::to_value(&current).unwrap()).unwrap();
    assert_eq!(
        rebuilt.openai_admin_key, None,
        "le JSON ne porte pas de clé"
    );
    rebuilt.carry_secrets_from(&current);
    assert_eq!(rebuilt.openai_admin_key.as_deref(), Some("sk-admin-x"));
}

#[cfg(unix)]
#[test]
fn dossier_en_0700_index_et_configuration_en_0600() {
    use std::os::unix::fs::PermissionsExt;
    let _s = Sandbox::new("perms");
    store::save_config(&Config::default()).unwrap();
    store::save_index(
        index_with(vec![event(trace_core::util::now_ms(), 10)]),
        &Config::default(),
    );

    let mode = |p: std::path::PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        mode(store::base_dir()),
        0o700,
        "l'index ne doit pas être lisible par les autres comptes"
    );
    assert_eq!(mode(store::config_path()), 0o600);
    assert_eq!(
        mode(store::index_path()),
        0o600,
        "il porte les noms de projets et les sessions"
    );
}

// ---------------------------------------------------------------------------
// Compaction
// ---------------------------------------------------------------------------

#[test]
fn la_compaction_replie_a_l_heure_et_conserve_les_totaux() {
    let now = trace_core::util::now_ms();
    // Calé sur une heure pleine : sans cela, le test échouait quand il tournait
    // dans les deux dernières minutes d'une heure.
    let old = (now - 200 * DAY_MS) / 3_600_000 * 3_600_000;
    // Trois requêtes dans la même heure, plus une récente.
    let events = vec![
        event(old, 100),
        event(old + 60_000, 50),
        event(old + 120_000, 25),
        event(now, 7),
    ];
    let r = store::compact(events, 90, now, 0);

    assert_eq!(r.events.len(), 2, "les trois anciennes se replient en une");
    assert_eq!(r.folded, 2);
    let folded = r
        .events
        .iter()
        .find(|e| e.compacted.as_deref() == Some("hour"))
        .unwrap();
    assert_eq!(
        folded.tokens.total, 175,
        "aucun token ne doit disparaître au repli"
    );
    assert_eq!(folded.requests, 3);
    assert_eq!(
        folded.session, None,
        "un agrégat horaire recouvre plusieurs sessions : aucune n'est inventée"
    );
}

#[test]
fn la_compaction_desactivee_ne_fait_rien() {
    let now = trace_core::util::now_ms();
    let events = vec![event(now - 500 * DAY_MS, 100)];
    assert_eq!(store::compact(events, 0, now, 0).events.len(), 1);
}

#[test]
fn un_agregat_deja_replie_n_est_pas_replie_une_seconde_fois() {
    let now = trace_core::util::now_ms();
    let mut already = event(now - 300 * DAY_MS, 500);
    already.compacted = Some("day".into());
    already.session = None;
    let r = store::compact(vec![already], 90, now, 0);
    assert_eq!(
        r.events[0].compacted.as_deref(),
        Some("day"),
        "un repli journalier reste journalier"
    );
    assert_eq!(r.events[0].tokens.total, 500);
}

#[test]
fn les_evenements_replies_restent_tries_dans_le_temps() {
    let now = trace_core::util::now_ms();
    let events = vec![
        event(now, 1),
        event(now - 300 * DAY_MS, 2),
        event(now - 100 * DAY_MS, 3),
    ];
    let r = store::compact(events, 90, now, 0);
    let mut sorted = r.events.iter().map(|e| e.ts).collect::<Vec<_>>();
    let original = sorted.clone();
    sorted.sort();
    assert_eq!(original, sorted, "la série journalière lit cet ordre");
}

// ---------------------------------------------------------------------------
// Index
// ---------------------------------------------------------------------------

#[test]
fn la_retention_elague_et_l_index_rendu_est_celui_qu_il_faut_garder() {
    let _s = Sandbox::new("retention");
    let now = trace_core::util::now_ms();
    let config = Config {
        retention_days: 30,
        compact_after_days: 0,
        ..Config::default()
    };
    let idx = index_with(vec![event(now - 400 * DAY_MS, 10), event(now, 20)]);

    let saved = store::save_index(idx, &config);
    assert_eq!(saved.events.len(), 1, "l'ancien événement est élagué");
    assert_eq!(saved.events[0].tokens.total, 20);
    // C'est bien l'index élagué qui est rendu : garder l'autre en mémoire
    // ferait diverger la vue et le fichier au prochain démarrage.
    assert_eq!(store::load_index(&config).events.len(), 1);
}

#[test]
fn un_elargissement_de_retention_force_une_relecture_complete() {
    let _s = Sandbox::new("elargissement");
    let now = trace_core::util::now_ms();
    let narrow = Config {
        retention_days: 30,
        compact_after_days: 0,
        ..Config::default()
    };
    let mut idx = index_with(vec![event(now, 20)]);
    idx.collectors
        .insert("claude-code".into(), Default::default());
    store::save_index(idx, &narrow);

    // L'historique élagué ne reviendra pas tout seul : les collecteurs
    // reprennent à un offset. Il faut remettre les offsets à zéro.
    let wide = Config {
        retention_days: 365,
        ..narrow.clone()
    };
    let reloaded = store::load_index(&wide);
    assert!(reloaded.reindexed);
    assert!(
        reloaded.collectors.is_empty(),
        "les offsets doivent repartir de zéro"
    );
    assert_eq!(
        reloaded.events.len(),
        1,
        "les événements déjà connus sont conservés"
    );
}

#[test]
fn une_signature_inchangee_evite_de_reecrire() {
    let _s = Sandbox::new("signature");
    let now = trace_core::util::now_ms();
    let config = Config {
        compact_after_days: 0,
        ..Config::default()
    };
    store::save_index(index_with(vec![event(now, 10)]), &config);
    let first = std::fs::metadata(store::index_path()).unwrap().len();

    // Rien n'a bougé : 2 Mo réécrits toutes les 60 s pour rien, c'est de
    // l'usure de disque, pas un problème de vitesse.
    let before = std::fs::read(store::index_path()).unwrap();
    store::save_index(index_with(vec![event(now, 10)]), &config);
    let after = std::fs::read(store::index_path()).unwrap();
    assert_eq!(before, after);
    assert_eq!(first, after.len() as u64);
}

/// Avec la compaction, réglage par défaut : sa borne suivait l'horloge à la
/// milliseconde, et l'index se réécrivait à chaque cycle.
#[test]
fn la_borne_de_compaction_ne_force_pas_une_ecriture_par_cycle() {
    let _s = Sandbox::new("signature-compaction");
    let now = trace_core::util::now_ms();
    let config = Config::default();
    store::save_index(index_with(vec![event(now, 10)]), &config);
    let first = store::load_index(&config).updated_at;

    std::thread::sleep(std::time::Duration::from_millis(20));
    store::save_index(store::load_index(&config), &config);
    assert_eq!(store::load_index(&config).updated_at, first);
}

#[test]
fn l_index_fait_l_aller_retour_sans_perte() {
    let _s = Sandbox::new("index-roundtrip");
    let now = trace_core::util::now_ms();
    let config = Config {
        compact_after_days: 0,
        ..Config::default()
    };
    let mut idx = index_with(vec![event(now - 1000, 10), event(now, 20)]);
    idx.collectors
        .insert("claude-code".into(), Default::default());
    idx.compacted_through = 42;
    store::save_index(idx, &config);

    let back = store::load_index(&config);
    assert_eq!(back.events.len(), 2);
    assert_eq!(
        back.events[0].tokens.total, 10,
        "l'ordre chronologique est gardé"
    );
    assert_eq!(back.events[1].tokens.total, 20);
    assert!(back.collectors.contains_key("claude-code"));
    assert_eq!(back.compacted_through, 42);
}

#[test]
fn deux_evenements_identiques_restent_deux_lignes() {
    let _s = Sandbox::new("index-doublons");
    let now = trace_core::util::now_ms();
    let config = Config {
        compact_after_days: 0,
        ..Config::default()
    };
    // Le contenu sert d'identifiant : deux enregistrements identiques ne
    // doivent pas se fondre en un seul, sous peine de perdre des tokens.
    store::save_index(index_with(vec![event(now, 10), event(now, 10)]), &config);
    assert_eq!(store::load_index(&config).events.len(), 2);
}

#[test]
fn un_evenement_retire_de_l_index_disparait_de_la_base() {
    let _s = Sandbox::new("index-retrait");
    let now = trace_core::util::now_ms();
    let config = Config {
        compact_after_days: 0,
        ..Config::default()
    };
    store::save_index(
        index_with(vec![event(now - 1000, 1), event(now, 2)]),
        &config,
    );
    store::save_index(index_with(vec![event(now, 2), event(now + 1, 3)]), &config);
    let totals: Vec<i64> = store::load_index(&config)
        .events
        .iter()
        .map(|e| e.tokens.total)
        .collect();
    assert_eq!(totals, vec![2, 3]);
}

#[test]
fn l_ancien_index_json_est_repris_puis_supprime() {
    let _s = Sandbox::new("index-migration");
    let now = trace_core::util::now_ms();
    let config = Config {
        compact_after_days: 0,
        ..Config::default()
    };
    let legacy = index_with(vec![event(now, 33)]);
    std::fs::write(
        store::legacy_index_path(),
        serde_json::to_string(&legacy).unwrap(),
    )
    .unwrap();

    let loaded = store::load_index(&config);
    assert_eq!(loaded.events.len(), 1, "l'historique JSON est relu");
    assert!(
        store::legacy_index_path().exists(),
        "un simple lecteur ne détruit rien"
    );

    store::save_index(loaded, &config);
    assert!(store::index_path().exists());
    assert!(
        !store::legacy_index_path().exists(),
        "une fois versé dans la base, l'ancien fichier disparaît"
    );
    assert_eq!(store::load_index(&config).events[0].tokens.total, 33);
}

// ---------------------------------------------------------------------------
// Propriété de l'index
// ---------------------------------------------------------------------------

/// Un processus assurément vivant, et assurément différent du nôtre.
///
/// Le PID 1 servait à cela côté JS. C'est vrai sous Unix, où init ne meurt
/// jamais ; Windows n'a pas d'init, et le test s'y trompait de conclusion.
/// Le parent y répondait, mais il obligeait à marquer les cas `cfg(unix)` —
/// et le chemin Windows de la détection, qui est le moins évident des deux,
/// n'était alors éprouvé nulle part.
///
/// On lance donc un vrai processus, sur les deux systèmes. Il vit le temps du
/// test et se fait tuer à sa sortie.
struct LiveProcess(std::process::Child);

impl LiveProcess {
    fn spawn() -> Self {
        let mut cmd = if cfg!(windows) {
            // `timeout` refuse une entrée redirigée et rend la main
            // immédiatement — le processus témoin serait mort avant d'être
            // interrogé. `ping` attend vraiment.
            let mut c = std::process::Command::new("cmd");
            c.args(["/c", "ping", "-n", "31", "127.0.0.1"]);
            c
        } else {
            let mut c = std::process::Command::new("sh");
            c.args(["-c", "sleep 30"]);
            c
        };
        // La sortie est jetée : `ping` en produit, et l'accumuler dans un
        // tube que personne ne lit finirait par bloquer l'enfant.
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());
        LiveProcess(cmd.spawn().expect("un processus enfant"))
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for LiveProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn mark_owner(pid: u32, at: i64) {
    std::fs::write(store::owner_path(), format!(r#"{{"pid":{pid},"at":{at}}}"#)).unwrap();
}

#[test]
fn notre_propre_marque_ne_nous_bloque_pas() {
    let _s = Sandbox::new("prop-self");
    let now = trace_core::util::now_ms();
    store::claim_ownership(now);
    assert!(!store::owned_by_another(now));
}

#[test]
fn une_marque_fraiche_d_un_processus_vivant_nous_met_en_lecture_seule() {
    let _s = Sandbox::new("prop-vivant");
    let now = trace_core::util::now_ms();
    let live = LiveProcess::spawn();
    mark_owner(live.pid(), now);
    assert!(store::owned_by_another(now));
}

#[test]
fn une_marque_perimee_ne_condamne_pas_l_index() {
    let _s = Sandbox::new("prop-perime");
    let now = trace_core::util::now_ms();
    let live = LiveProcess::spawn();
    mark_owner(live.pid(), now - store::OWNER_STALE_MS - 1000);
    assert!(
        !store::owned_by_another(now),
        "un propriétaire tué sans relâcher ne bloque pas à vie"
    );
}

#[test]
fn un_processus_mort_ne_condamne_pas_l_index() {
    let _s = Sandbox::new("prop-mort");
    let now = trace_core::util::now_ms();
    // Un PID hors de portée du système : introuvable, donc sans propriétaire.
    mark_owner(0x7fff_fffe, now);
    assert!(!store::owned_by_another(now));
}

#[test]
fn un_second_processus_n_ecrase_pas_l_index_du_premier() {
    let _s = Sandbox::new("prop-ecrasement");
    let now = trace_core::util::now_ms();
    let config = Config {
        compact_after_days: 0,
        ..Config::default()
    };
    let mut first = index_with(vec![event(now, 10)]);
    first.collectors.insert("a".into(), Default::default());
    store::save_index(first, &config);
    let written = std::fs::read(store::index_path()).unwrap();

    // Un autre processus tient désormais la marque.
    let live = LiveProcess::spawn();
    mark_owner(live.pid(), now);
    store::reset_signature();
    let result = store::save_index(index_with(vec![]), &config);

    assert_eq!(
        std::fs::read(store::index_path()).unwrap(),
        written,
        "le fichier du propriétaire est intact"
    );
    assert_eq!(
        result.version, 2,
        "l'appelant reçoit tout de même son index élagué, en mémoire"
    );
}

#[test]
fn read_only_suffit_a_empecher_toute_ecriture() {
    let _s = Sandbox::new("prop-readonly");
    let config = Config {
        read_only: true,
        ..Config::default()
    };
    store::save_index(index_with(vec![]), &config);
    assert!(!store::index_path().exists());
}

#[test]
fn relacher_la_propriete_efface_notre_marque_et_pas_celle_d_un_autre() {
    let _s = Sandbox::new("prop-release");
    let now = trace_core::util::now_ms();
    store::claim_ownership(now);
    store::release_ownership();
    assert!(!store::owner_path().exists());

    mark_owner(0x7fff_fffe, now);
    store::release_ownership();
    assert!(
        store::owner_path().exists(),
        "on n'efface pas la marque d'un autre processus"
    );
}

#[test]
fn un_quota_trop_ancien_est_elague_comme_les_evenements() {
    let _s = Sandbox::new("quota-retention");
    let now = trace_core::util::now_ms();
    let config = Config {
        retention_days: 30,
        compact_after_days: 0,
        ..Config::default()
    };
    let mut idx = index_with(vec![event(now, 5)]);
    idx.quota = vec![
        Quota {
            source: "claude-code".into(),
            ts: now - 400 * DAY_MS,
            kind: "five_hour".into(),
            status: None,
            resets_at: 0,
            using_overage: false,
            cause: trace_core::collectors::Cause::Unknown,
            used_percent: None,
            window_minutes: None,
            plan: None,
        },
        Quota {
            source: "claude-code".into(),
            ts: now,
            kind: "five_hour".into(),
            status: None,
            resets_at: 0,
            using_overage: false,
            cause: trace_core::collectors::Cause::Unknown,
            used_percent: None,
            window_minutes: None,
            plan: None,
        },
    ];
    let saved = store::save_index(idx, &config);
    assert_eq!(saved.quota.len(), 1);
}

// ---------------------------------------------------------------------------
// Ne jamais perdre l'historique
// ---------------------------------------------------------------------------

#[test]
fn un_index_illisible_n_est_jamais_ecrase() {
    let _s = Sandbox::new("illisible");
    let garbage = b"ceci n'est pas une base SQLite, mais elle pourrait etre reparee";
    std::fs::write(store::index_path(), garbage).unwrap();
    let config = Config::default();

    let mut idx = store::load_index(&config);
    assert!(idx.unreadable);
    idx.events = vec![event(trace_core::util::now_ms(), 1)];
    store::save_index(idx, &config);
    assert_eq!(std::fs::read(store::index_path()).unwrap(), garbage);
}

#[test]
fn l_ancien_index_json_est_garde_de_cote() {
    let _s = Sandbox::new("bak");
    let now = trace_core::util::now_ms();
    let text = serde_json::to_string(&index_with(vec![event(now, 33)])).unwrap();
    std::fs::write(store::legacy_index_path(), &text).unwrap();
    let config = Config::default();
    store::save_index(store::load_index(&config), &config);
    let bak = store::legacy_index_path().with_extension("json.bak");
    assert_eq!(std::fs::read_to_string(bak).unwrap(), text);
}

#[test]
fn les_offsets_se_mettent_a_jour_fichier_par_fichier() {
    use trace_core::collectors::{CollectorState, FileCursor};
    let _s = Sandbox::new("offsets");
    let config = Config::default();
    let now = trace_core::util::now_ms();
    let save = |files: &[(&str, u64)]| {
        let mut idx = index_with(vec![event(now, 1)]);
        let files = files
            .iter()
            .map(|(p, offset)| {
                let cursor = FileCursor {
                    offset: *offset,
                    ..Default::default()
                };
                (p.to_string(), cursor)
            })
            .collect();
        idx.collectors
            .insert("claude-code".into(), CollectorState { files });
        store::save_index(idx, &config);
        store::load_index(&config).collectors["claude-code"]
            .files
            .iter()
            .map(|(p, c)| (p.clone(), c.offset))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(save(&[("a", 1), ("b", 2)]).len(), 2);
    let after = save(&[("a", 5)]);
    assert_eq!(after.len(), 1);
    assert_eq!(after["a"], 5);
}

#[test]
fn un_index_d_avant_les_sous_agents_est_relu_sans_rien_perdre() {
    let now = trace_core::util::now_ms();
    let mut old = index_with(vec![event(now, 10)]);
    old.retention_days = Config::default().retention_days;
    old.features = 0;
    old.collectors
        .insert("claude-code".into(), Default::default());
    let idx = store::adapt_index(old, &Config::default());
    assert!(idx.collectors.is_empty());
    assert_eq!(idx.events.len(), 1);
}

#[test]
fn une_retention_nulle_ou_demesuree_n_efface_rien() {
    for days in [0, -1, i64::MAX] {
        let _s = Sandbox::new("retention-limite");
        let now = trace_core::util::now_ms();
        let config = Config {
            retention_days: days,
            compact_after_days: i64::MAX,
            ..Config::default()
        };
        let old = event(now - 4000 * DAY_MS, 10);
        let saved = store::save_index(index_with(vec![old]), &config);
        assert_eq!(saved.events.len(), 1, "rétention {days}");
        assert_eq!(store::load_index(&config).events.len(), 1);
    }
}

#[test]
fn une_ligne_illisible_reste_dans_la_base() {
    let _s = Sandbox::new("ligne-future");
    let now = trace_core::util::now_ms();
    let config = Config::default();
    store::save_index(index_with(vec![event(now - 1, 10)]), &config);
    let count = || -> i64 {
        rusqlite::Connection::open(store::index_path())
            .unwrap()
            .query_row("SELECT count(*) FROM events", [], |r| r.get(0))
            .unwrap()
    };
    rusqlite::Connection::open(store::index_path())
        .unwrap()
        .execute(
            "INSERT INTO events (id, ts, data) VALUES ('futur', 1, '{\"v\":3}')",
            [],
        )
        .unwrap();

    let mut idx = store::load_index(&config);
    assert_eq!(idx.events.len(), 1, "écartée à la lecture");
    idx.events = vec![event(now, 20)];
    store::save_index(idx, &config);
    assert_eq!(count(), 2, "l'ancienne est retirée, l'illisible reste");
}

#[test]
fn une_base_vide_ne_masque_pas_l_ancien_index() {
    let _s = Sandbox::new("base-vide");
    let config = Config::default();
    let old = index_with(vec![event(trace_core::util::now_ms(), 33)]);
    std::fs::write(
        store::legacy_index_path(),
        serde_json::to_string(&old).unwrap(),
    )
    .unwrap();
    // La première écriture a créé le fichier, puis échoué.
    std::fs::write(store::index_path(), b"").unwrap();
    assert_eq!(store::load_index(&config).events.len(), 1);
}

#[test]
fn une_base_sans_version_mais_pleine_n_est_pas_ecrasee() {
    let _s = Sandbox::new("sans-version");
    let config = Config::default();
    let now = trace_core::util::now_ms();
    store::save_index(index_with(vec![event(now, 10)]), &config);
    rusqlite::Connection::open(store::index_path())
        .unwrap()
        .execute("DELETE FROM meta", [])
        .unwrap();
    assert!(store::load_index(&config).unreadable);
}

#[test]
fn une_sauvegarde_de_l_ancien_index_n_est_jamais_remplacee() {
    let s = Sandbox::new("bak-double");
    let config = Config::default();
    let bak = store::legacy_index_path().with_extension("json.bak");
    std::fs::write(&bak, "des mois purges ailleurs").unwrap();
    std::fs::write(store::legacy_index_path(), "{}").unwrap();
    store::save_index(
        index_with(vec![event(trace_core::util::now_ms(), 1)]),
        &config,
    );
    assert_eq!(
        std::fs::read_to_string(&bak).unwrap(),
        "des mois purges ailleurs"
    );
    let kept = std::fs::read_dir(&s.dir)
        .unwrap()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().ends_with(".bak"))
        .count();
    assert_eq!(kept, 2);
}

#[test]
fn un_sous_champ_absent_ne_reinitialise_pas_la_configuration() {
    let _s = Sandbox::new("cfg-sous-champ");
    std::fs::write(
        store::config_path(),
        r#"{"currency":"EUR","carbon":{"gridKey":"france"},"alerts":{"enabled":false}}"#,
    )
    .unwrap();
    let c = store::load_config();
    assert_eq!(c.currency, "EUR");
    assert_eq!(c.carbon.grid_key, "france");
    assert_eq!(c.carbon.local_grid_key, "france");
    assert!(!c.alerts.enabled);
    assert_eq!(c.alerts.thresholds, vec![80.0, 95.0]);
}

#[test]
fn une_configuration_illisible_est_mise_de_cote() {
    let _s = Sandbox::new("cfg-illisible");
    let text = r#"{"currency":"EUR", "limits": {"#;
    std::fs::write(store::config_path(), text).unwrap();
    let c = store::load_config();
    assert_eq!(c.currency, "USD");
    store::save_config(&c).unwrap();
    let aside = store::config_path().with_extension("unreadable.json");
    assert_eq!(std::fs::read_to_string(aside).unwrap(), text);
}

#[test]
fn une_cle_mal_collee_est_refusee() {
    let _s = Sandbox::new("cle-mal-formee");
    for bad in ["sk-ant\nadmin", "sk-ant\u{a0}admin", "clé"] {
        assert!(trace_core::secrets::set("anthropic", Some(bad)).is_err());
    }
    assert_eq!(trace_core::secrets::get("anthropic"), None);
    trace_core::secrets::set("anthropic", Some(" sk-ant-admin \n")).unwrap();
    assert_eq!(
        trace_core::secrets::get("anthropic").as_deref(),
        Some("sk-ant-admin")
    );
}
