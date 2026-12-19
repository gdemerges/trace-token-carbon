//! L'abonnement vaut-il son prix ?
//!
//! Un forfait se paie au mois, l'API au token. On compare donc ce que l'usage
//! du mois EN COURS aurait coûté aux tarifs publiés avec le prix du forfait.
//!
//! Seules les sources locales comptent : un rapport d'organisation décrit de
//! l'usage déjà facturé au token, qui n'a rien à voir avec l'abonnement.

use crate::budget::{self, month_bounds};
use crate::collectors::Event;
use crate::models::{resolve_model, Model};
use crate::pricing::cost_at;
use crate::provenance::{is_request_grain, meta};
use crate::store::Config;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionStatus {
    pub family: &'static str,
    #[serde(rename = "monthlyUSD")]
    pub monthly_usd: f64,
    #[serde(rename = "apiEquivalentUSD")]
    pub api_equivalent_usd: f64,
    /// Équivalent API rapporté au prix : au-dessus de 1, le forfait est
    /// rentabilisé.
    pub ratio: f64,
    /// L'instant où l'usage du mois a dépassé le prix du forfait.
    pub break_even_at: Option<i64>,
    #[serde(rename = "projectedUSD")]
    pub projected_usd: Option<f64>,
    /// Un modèle au moins n'a pas de tarif : l'équivalent est un plancher.
    pub cost_incomplete: bool,
    pub month_start: i64,
    pub month_end: i64,
}

pub fn status(events: &[Event], config: &Config, now: i64) -> Vec<SubscriptionStatus> {
    [
        ("anthropic", config.subscriptions.anthropic),
        ("openai", config.subscriptions.openai),
    ]
    .into_iter()
    .filter_map(|(family, price)| {
        let price = price.filter(|p| p.is_finite() && *p > 0.0)?;
        Some(one(events, config, now, family, price))
    })
    .collect()
}

fn one(
    events: &[Event],
    config: &Config,
    now: i64,
    family: &'static str,
    price: f64,
) -> SubscriptionStatus {
    let (month_start, month_end) = month_bounds(now);
    let mut own: Vec<&Event> = events
        .iter()
        .filter(|e| is_request_grain(&e.source) && meta(&e.source).family == family)
        .collect();
    own.sort_by_key(|e| e.ts);

    let pace_from = budget::pace_start(now);
    let mut models: HashMap<&str, Model> = HashMap::new();
    let (mut spent, mut recent) = (0.0, 0.0);
    let mut break_even_at = None;
    let mut cost_incomplete = false;
    for e in own
        .iter()
        .filter(|e| e.ts >= month_start.min(pace_from) && e.ts <= now)
    {
        let model = models
            .entry(e.model.as_str())
            .or_insert_with(|| resolve_model(&e.model, Some(&config.model_overrides)));
        let in_month = e.ts >= month_start;
        let Some(c) = cost_at(&e.tokens, model, e.ts) else {
            cost_incomplete |= in_month;
            continue;
        };
        if e.ts >= pace_from {
            recent += c;
        }
        if in_month {
            spent += c;
            if break_even_at.is_none() && spent >= price {
                break_even_at = Some(e.ts);
            }
        }
    }

    SubscriptionStatus {
        family,
        monthly_usd: price,
        api_equivalent_usd: spent,
        ratio: spent / price,
        break_even_at,
        projected_usd: budget::project(spent, recent, own.first().map(|e| e.ts), now, month_end),
        cost_incomplete,
        month_start,
        month_end,
    }
}
