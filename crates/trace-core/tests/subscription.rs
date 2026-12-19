//! Rentabilité de l'abonnement et part des sous-agents.

use trace_core::aggregate::{report, Options};
use trace_core::budget::month_bounds;
use trace_core::collectors::Event;
use trace_core::store::Config;
use trace_core::subscription::status;
use trace_core::util::{now_ms, Tokens};

/// Un événement à `usd` dollars pile : Opus 5 facture 25 $ le million en sortie.
fn spend(ts: i64, source: &str, usd: i64, subagent: bool) -> Event {
    let output = usd * 40_000;
    Event {
        ts,
        source: source.into(),
        model: "claude-opus-5".into(),
        project: None,
        session: None,
        tokens: Tokens {
            output,
            total: output,
            ..Tokens::empty()
        },
        requests: 1,
        subagent,
        compacted: None,
        machine: None,
    }
}

#[test]
fn le_point_mort_est_l_instant_du_depassement() {
    let start = month_bounds(now_ms()).0;
    let day = 86_400_000;
    let now = start + 10 * day;
    let events = vec![
        spend(start - 1, "claude-code", 500, false), // le mois d'avant
        spend(start + day, "claude-code", 60, false),
        spend(start + 2 * day, "claude-code", 50, false),
        spend(start + 3 * day, "anthropic-api", 900, false), // déjà facturé au token
    ];
    let mut config = Config::default();
    assert!(status(&events, &config, now).is_empty());

    config.subscriptions.anthropic = Some(100.0);
    let s = status(&events, &config, now);
    assert_eq!(s.len(), 1);
    assert!((s[0].api_equivalent_usd - 110.0).abs() < 1e-6);
    assert!((s[0].ratio - 1.1).abs() < 1e-6);
    assert_eq!(s[0].break_even_at, Some(start + 2 * day));
}

#[test]
fn la_part_des_sous_agents_porte_sur_claude_code_seul() {
    let now = now_ms();
    let events = vec![
        spend(now - 3000, "claude-code", 3, false),
        spend(now - 2000, "claude-code", 1, true),
        spend(now - 1000, "codex-cli", 96, false),
    ];
    let s = report(&events, &Options::default()).totals.subagents;
    assert_eq!(s.requests, 1);
    assert!((s.share - 0.25).abs() < 1e-9);
    assert!((s.cost_usd - 1.0).abs() < 1e-9);
}
