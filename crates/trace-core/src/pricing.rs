//! Coût monétaire d'un volume de tokens, en USD.

use crate::models::{Model, Pricing, CACHE_MULTIPLIERS};
use crate::util::{LongPart, Tokens};

/// Un fournisseur `local` fait tourner le modèle sur votre machine : le coût
/// monétaire est nul, l'empreinte carbone ne l'est pas.
const LOCAL: &str = "local";

fn per_million(n: i64, rate: f64) -> f64 {
    (n as f64 / 1_000_000.0) * rate
}

/// Les tokens d'un modèle, rangés par période tarifaire.
///
/// Le prix s'applique après l'agrégation ; or un groupe peut enjamber un
/// changement de tarif. On additionne donc séparément ce qui n'a pas été payé
/// au même prix.
#[derive(Debug, Clone, Default)]
pub struct Dated(Vec<Option<Tokens>>);

impl Dated {
    pub fn add(&mut self, model: &Model, ts: i64, tokens: &Tokens) {
        let period = model.rate_period(ts);
        if self.0.len() <= period {
            self.0.resize(period + 1, None);
        }
        self.0[period].get_or_insert_with(Tokens::empty).add(tokens);
    }

    fn sum(
        &self,
        model: &Model,
        f: fn(&Tokens, &Model, Option<Pricing>) -> Option<f64>,
    ) -> Option<f64> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(period, t)| Some((period, t.as_ref()?)))
            .map(|(period, t)| f(t, model, model.period_pricing(period)))
            .sum()
    }

    pub fn cost(&self, model: &Model) -> Option<f64> {
        self.sum(model, cost_with)
    }

    pub fn cost_without_cache(&self, model: &Model) -> Option<f64> {
        self.sum(model, without_cache_with)
    }
}

/// Coût d'un volume de tokens au tarif en vigueur à un instant.
pub fn cost_at(tokens: &Tokens, model: &Model, ts: i64) -> Option<f64> {
    cost_with(tokens, model, model.pricing_at(ts))
}

/// Coût d'un volume de tokens, au tarif en cours.
///
/// Les tarifs sont exprimés par million de tokens. Le cache suit les
/// multiplicateurs Anthropic — d'où la distinction entre `cache_write5m` et
/// `cache_write1h`, que les journaux de Claude Code fournissent.
///
/// Rend `None`, et non `Some(0.0)`, quand le modèle n'a pas de tarif connu :
/// un coût inconnu ne doit pas se fondre dans un total en se faisant passer
/// pour la gratuité. Les modèles locaux, eux, valent bien zéro.
pub fn cost(tokens: &Tokens, model: &Model) -> Option<f64> {
    cost_with(tokens, model, model.pricing)
}

fn cost_with(tokens: &Tokens, model: &Model, pricing: Option<Pricing>) -> Option<f64> {
    let Some(p) = pricing else {
        return if model.provider == LOCAL {
            Some(0.0)
        } else {
            None
        };
    };

    // `cache_write5m` et `cache_write1h` sont facturés, `cache_write` ne l'est
    // PAS : c'est leur somme, gardée pour l'affichage et pour le calcul du
    // volume total. Le tarifer en plus reviendrait à compter deux fois toute
    // écriture de cache. La répartition entre les deux TTL est faite une seule
    // fois, à la source, par [`Tokens::split_cache_write`].
    let rate = |t: LongPart, input: f64, output: f64, cache_read: f64| {
        per_million(t.input, input)
            + per_million(t.output, output)
            + per_million(t.cache_read, cache_read)
            + per_million(t.cache_write5m, input * CACHE_MULTIPLIERS.write5m)
            + per_million(t.cache_write1h, input * CACHE_MULTIPLIERS.write1h)
    };
    let all = LongPart {
        input: tokens.input,
        output: tokens.output,
        cache_read: tokens.cache_read,
        cache_write5m: tokens.cache_write5m,
        cache_write1h: tokens.cache_write1h,
    };
    let base = |part| rate(part, p.input, p.output, p.cache_read_rate());
    Some(match p.long_prompt {
        Some(l) => {
            base(all.minus(&tokens.long)) + rate(tokens.long, l.input, l.output, l.cache_read)
        }
        None => base(all),
    })
}

/// Ce que le même volume aurait coûté SANS cache.
///
/// C'est ce qui chiffre l'économie réelle du cache, qui est le plus souvent le
/// poste d'optimisation numéro un d'un usage type Claude Code.
pub fn cost_without_cache(tokens: &Tokens, model: &Model) -> Option<f64> {
    without_cache_with(tokens, model, model.pricing)
}

fn without_cache_with(tokens: &Tokens, model: &Model, pricing: Option<Pricing>) -> Option<f64> {
    let Some(p) = pricing else {
        return if model.provider == LOCAL {
            Some(0.0)
        } else {
            None
        };
    };
    let all_input = tokens.input + tokens.cache_read + tokens.cache_write;
    let l = tokens.long;
    let long_input = l.input + l.cache_read + l.cache_write5m + l.cache_write1h;
    Some(match p.long_prompt {
        Some(long) => {
            per_million(all_input - long_input, p.input)
                + per_million(tokens.output - l.output, p.output)
                + per_million(long_input, long.input)
                + per_million(l.output, long.output)
        }
        None => per_million(all_input, p.input) + per_million(tokens.output, p.output),
    })
}
