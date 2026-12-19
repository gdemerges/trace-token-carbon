//! Le tarif d'époque : un prix qui change ne doit pas réécrire le passé.

use std::collections::HashMap;
use trace_core::aggregate::{report, Options};
use trace_core::budget::costs_between;
use trace_core::collectors::Event;
use trace_core::models::{
    prices_age, resolve_model, FormerRate, ModelOverride, Pricing, PRICES_STALE_DAYS,
};
use trace_core::pricing::cost_at;
use trace_core::store::Config;
use trace_core::util::Tokens;

const DAY_MS: i64 = 86_400_000;

fn day(iso: &str) -> i64 {
    let d = chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d").unwrap();
    d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis()
}

fn pricing(input: f64) -> Pricing {
    Pricing {
        input,
        output: input * 5.0,
        cache_read: None,
        long_prompt: None,
    }
}

/// Un modèle à 10 $ jusqu'au 1er mars exclu, à 4 $ ensuite.
fn overrides() -> HashMap<String, ModelOverride> {
    HashMap::from([(
        "modele-essai".to_string(),
        ModelOverride {
            provider: Some("anthropic".into()),
            pricing: Some(pricing(4.0)),
            former: vec![FormerRate {
                until: "2026-03-01".into(),
                pricing: pricing(10.0),
            }],
            ..ModelOverride::default()
        },
    )])
}

fn event(ts: i64) -> Event {
    Event {
        ts,
        source: "claude-code".into(),
        model: "modele-essai".into(),
        project: None,
        session: None,
        tokens: Tokens {
            input: 1_000_000,
            total: 1_000_000,
            ..Tokens::empty()
        },
        requests: 1,
        subagent: false,
        compacted: None,
        machine: None,
    }
}

#[test]
fn le_tarif_change_le_jour_dit_et_pas_avant() {
    let o = overrides();
    let m = resolve_model("modele-essai", Some(&o));
    let change = day("2026-03-01");
    let t = event(0).tokens;
    assert_eq!(cost_at(&t, &m, change - 1), Some(10.0));
    assert_eq!(cost_at(&t, &m, change), Some(4.0));
}

#[test]
fn un_groupe_qui_enjambe_le_changement_additionne_les_deux_prix() {
    let change = day("2026-03-01");
    let events = vec![event(change - DAY_MS), event(change + DAY_MS)];
    let r = report(
        &events,
        &Options {
            from: Some(change - 5 * DAY_MS),
            to: Some(change + 5 * DAY_MS),
            model_overrides: Some(overrides()),
            ..Options::default()
        },
    );
    assert_eq!(r.by_model.len(), 1);
    assert!((r.totals.cost_usd - 14.0).abs() < 1e-9);
    assert!((r.totals.cost_without_cache_usd - 14.0).abs() < 1e-9);

    let config = Config {
        model_overrides: overrides(),
        ..Config::default()
    };
    let costs = costs_between(
        &events,
        &[(change - 5 * DAY_MS, change + 5 * DAY_MS)],
        &config,
    );
    assert!((costs[0].0 - 14.0).abs() < 1e-9);
}

#[test]
fn une_date_illisible_ecarte_l_ancien_tarif() {
    let mut o = overrides();
    o.get_mut("modele-essai").unwrap().former[0].until = "mars".into();
    let m = resolve_model("modele-essai", Some(&o));
    assert_eq!(m.pricing_at(0).unwrap().input, 4.0);
}

#[test]
fn les_tarifs_se_periment_au_bout_du_delai() {
    let read = day(trace_core::models::PRICES_READ_ON);
    assert!(!prices_age(read + PRICES_STALE_DAYS * DAY_MS).stale);
    assert!(prices_age(read + (PRICES_STALE_DAYS + 1) * DAY_MS).stale);
    // Une horloge en retard ne donne pas un âge négatif.
    assert_eq!(prices_age(read - 10 * DAY_MS).age_days, 0);
}
