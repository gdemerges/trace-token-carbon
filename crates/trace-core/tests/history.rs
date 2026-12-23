//! L'import d'un autre poste : jamais deux fois, jamais dans les jauges, jamais
//! un fichier douteux.

use std::sync::{Mutex, MutexGuard};
use trace_core::collectors::Event;
use trace_core::history;
use trace_core::ratelimits::window_events;
use trace_core::store::{self, Config, Index};
use trace_core::util::{now_ms, Tokens};

static SERIAL: Mutex<()> = Mutex::new(());
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

/// Deux postes, deux dossiers. `TRACE_HOME` désigne celui qu'on incarne.
struct Posts {
    root: std::path::PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl Posts {
    fn new(name: &str) -> Self {
        let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("trace-hist-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        trace_core::secrets::use_memory_backend();
        Posts {
            root,
            _guard: guard,
        }
    }
    fn sit_at(&self, post: &str) {
        std::env::set_var("TRACE_HOME", self.root.join(post));
        store::reset_signature();
    }
}

impl Drop for Posts {
    fn drop(&mut self) {
        std::env::remove_var("TRACE_HOME");
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn event(ts: i64, total: i64) -> Event {
    Event {
        ts,
        source: "claude-code".into(),
        model: "claude-opus-5-5".into(),
        project: Some("trace".into()),
        session: Some("secrete".into()),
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

fn index(events: Vec<Event>) -> Index {
    Index {
        version: store::INDEX_VERSION,
        events,
        ..Index::default()
    }
}

fn total(i: &Index) -> i64 {
    i.events.iter().map(|e| e.tokens.total).sum()
}

#[test]
fn importer_deux_fois_ne_compte_qu_une_fois() {
    let p = Posts::new("double");
    let now = now_ms();
    p.sit_at("windows");
    let first = history::export(&[event(now - 2 * DAY, 100)], now - DAY).unwrap();
    let second = history::export(
        &[event(now - 2 * DAY, 100), event(now - 2 * HOUR, 50)],
        now - HOUR,
    )
    .unwrap();
    assert!(!first.contains("secrete"), "la session reste sur son poste");

    p.sit_at("mac");
    let cfg = Config::default();
    let here = index(vec![event(now - HOUR, 7)]);
    let (a, _) = history::import(&here, &cfg, &first, now).unwrap();
    assert_eq!(total(&a), 107);
    let (a, _) = history::import(&a, &cfg, &first, now).unwrap();
    assert_eq!(total(&a), 107);
    let (b, done) = history::import(&a, &cfg, &second, now).unwrap();
    assert_eq!(total(&b), 157);
    assert_eq!(done.requests, 2);
    // Un fichier plus ancien ne ramène pas en arrière.
    assert!(history::import(&b, &cfg, &first, now).is_err());

    // Relu depuis la base, le poste est toujours là.
    let reread = store::load_index(&cfg);
    assert_eq!(total(&reread), 157);
    assert_eq!(reread.machines.len(), 1);

    let removed = history::remove(&reread, &cfg, &done.id).unwrap();
    assert_eq!(total(&removed), 7);
    assert!(removed.machines.is_empty());
    assert_eq!(total(&store::load_index(&cfg)), 7);
}

#[test]
fn ce_que_l_autre_poste_a_purge_est_conserve() {
    let p = Posts::new("purge");
    let now = now_ms();
    p.sit_at("windows");
    let before = history::export(&[event(now - 20 * DAY, 100)], now - 10 * DAY).unwrap();
    let after = history::export(&[event(now - 5 * DAY, 30)], now - DAY).unwrap();
    p.sit_at("mac");
    let cfg = Config::default();
    let (a, _) = history::import(&index(vec![]), &cfg, &before, now).unwrap();
    let (b, _) = history::import(&a, &cfg, &after, now).unwrap();
    assert_eq!(total(&b), 130);
}

#[test]
fn un_rafraichissement_garde_les_postes_importes() {
    let p = Posts::new("cycle");
    let now = now_ms();
    p.sit_at("windows");
    let file = history::export(&[event(now - 2 * DAY, 100)], now - DAY).unwrap();
    p.sit_at("mac");
    let cfg = Config {
        disabled_sources: ["claude-code", "codex-cli", "anthropic-oauth"]
            .map(String::from)
            .to_vec(),
        ..Config::default()
    };
    let (a, _) = history::import(&index(vec![]), &cfg, &file, now).unwrap();
    let state = trace_core::core::refresh_from(a, cfg.clone(), true, false);
    assert_eq!(total(&state.index), 100);
    assert_eq!(state.index.machines.len(), 1);
    // Une rétention élargie relit tout : l'import, lui, n'a rien à relire.
    let wider = Config {
        retention_days: cfg.retention_days + 1,
        ..cfg
    };
    let state = trace_core::core::refresh_from(state.index, wider, true, false);
    assert_eq!(total(&state.index), 100);
    assert_eq!(state.index.machines.len(), 1);
}

#[test]
fn un_poste_importe_ne_touche_ni_les_jauges_ni_l_export() {
    let p = Posts::new("jauges");
    let now = now_ms();
    p.sit_at("windows");
    let file = history::export(&[event(now - 2 * HOUR, 100)], now - HOUR).unwrap();
    p.sit_at("mac");
    let here = index(vec![event(now - HOUR, 7)]);
    let (a, _) = history::import(&here, &Config::default(), &file, now).unwrap();
    assert_eq!(window_events(&a.events, "anthropic").len(), 1);
    // Réexporter l'import ferait revenir un poste chez lui, en double.
    let out: serde_json::Value =
        serde_json::from_str(&history::export(&a.events, now).unwrap()).unwrap();
    assert_eq!(out["events"].as_array().unwrap().len(), 1);
}

#[test]
fn un_fichier_douteux_est_refuse_en_entier() {
    let p = Posts::new("douteux");
    let now = now_ms();
    p.sit_at("windows");
    let good = history::export(&[event(now - 2 * DAY, 100)], now - DAY).unwrap();
    // Son propre export : il compterait tout deux fois.
    let cfg = Config::default();
    assert!(history::import(&index(vec![]), &cfg, &good, now).is_err());

    p.sit_at("mac");
    let tamper = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&good).unwrap();
        f(&mut v);
        history::import(&index(vec![]), &cfg, &v.to_string(), now)
    };
    assert!(tamper(&|_| ()).is_ok());
    assert!(tamper(&|v| v["format"] = "autre".into()).is_err());
    assert!(tamper(&|v| v["version"] = 99.into()).is_err());
    assert!(tamper(&|v| v["id"] = "../x".into()).is_err());
    assert!(tamper(&|v| v["exportedAt"] = (now + 10 * DAY).into()).is_err());
    assert!(tamper(&|v| v["events"][0]["tokens"]["input"] = (-5).into()).is_err());
    assert!(tamper(&|v| v["events"][0]["tokens"]["total"] = 1.into()).is_err());
    assert!(tamper(&|v| v["events"][0]["source"] = "anthropic-api".into()).is_err());
    assert!(history::import(&index(vec![]), &cfg, "pas du json", now).is_err());
}

#[test]
fn un_import_non_ecrit_se_dit() {
    let p = Posts::new("lecture");
    let now = now_ms();
    p.sit_at("windows");
    let file = history::export(&[event(now - 2 * DAY, 100)], now - DAY).unwrap();
    p.sit_at("mac");
    let cfg = Config {
        read_only: true,
        ..Config::default()
    };
    assert!(history::import(&index(vec![]), &cfg, &file, now).is_err());
}

#[test]
fn un_nom_importe_ne_pilote_pas_le_terminal() {
    let p = Posts::new("controle");
    let now = now_ms();
    p.sit_at("windows");
    let good = history::export(&[event(now - 2 * DAY, 100)], now - DAY).unwrap();
    p.sit_at("mac");
    let mut v: serde_json::Value = serde_json::from_str(&good).unwrap();
    v["name"] = "\u{1b}[2JPC".into();
    v["events"][0]["project"] = "tra\u{0}ce\u{7}".into();
    let (next, done) =
        history::import(&index(vec![]), &Config::default(), &v.to_string(), now).unwrap();
    assert_eq!(done.name, "[2JPC");
    assert_eq!(next.events[0].project.as_deref(), Some("trace"));
}
