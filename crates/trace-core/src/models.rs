//! Registre canonique des modèles.
//!
//! Deux familles d'information cohabitent ici, et elles n'ont PAS le même
//! statut épistémique — l'interface doit les distinguer :
//!
//!  - `pricing` : tarifs publics, en USD par million de tokens. Factuel, mais
//!    volatil, à revérifier à chaque édition d'un livrable audité.
//!  - `params`  : nombre de paramètres (total / actifs), en milliards. Pour
//!    les modèles fermés ces valeurs ne sont PAS divulguées : ce sont des
//!    fourchettes d'estimation, exactement comme le fait EcoLogits pour les
//!    modèles propriétaires. D'où `confidence` et les bornes min/max, qui se
//!    propagent jusqu'à la fourchette carbone affichée.

use crate::util::{LongPart, Tokens};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Multiplicateurs de cache Anthropic, repris par les autres fournisseurs qui
/// facturent le cache : lecture 0,1x le tarif d'entrée, écriture 1,25x en TTL
/// 5 minutes et 2x en TTL 1 heure.
#[derive(Debug, Clone, Copy)]
pub struct CacheMultipliers {
    pub read: f64,
    pub write5m: f64,
    pub write1h: f64,
}

pub const CACHE_MULTIPLIERS: CacheMultipliers = CacheMultipliers {
    read: 0.1,
    write5m: 1.25,
    write1h: 2.0,
};

/// Fourchette d'estimation. `min == max` signifie une valeur connue avec
/// certitude — et non une estimation qui aurait bien tourné.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    pub mid: f64,
}

impl Range {
    pub const fn new(min: f64, max: f64) -> Self {
        Self {
            min,
            max,
            mid: (min + max) / 2.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    /// Valeur publiée par le fournisseur.
    Disclosed,
    /// Fourchette déduite, assumée comme telle.
    Estimated,
    /// Modèle hors registre.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ParamSource {
    InferredFromBehaviour,
    TraceDerived,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamProfile {
    pub total: Range,
    pub active: Range,
    pub confidence: Confidence,
    pub source: ParamSource,
    /// D'où vient la fourchette. Pas « estimation », mais le raisonnement qui
    /// la borne : c'est la première ligne qu'un vérificateur demande à
    /// justifier, puisque c'est la source d'incertitude DOMINANTE du calcul.
    pub basis: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pricing {
    /// USD par million de tokens d'entrée.
    pub input: f64,
    /// USD par million de tokens de sortie.
    pub output: f64,
    /// USD par million de tokens LUS en cache. Absent = 0,1x l'entrée, le
    /// multiplicateur historique ; les modèles récents descendent plus bas.
    #[serde(default, rename = "cacheRead", skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    /// Le tarif des requêtes au prompt long, quand le fournisseur en a un.
    #[serde(
        default,
        rename = "longPrompt",
        skip_serializing_if = "Option::is_none"
    )]
    pub long_prompt: Option<LongPrompt>,
}

/// Tarif appliqué à TOUTE la requête dès que son prompt — cache compris —
/// dépasse le seuil.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LongPrompt {
    /// En tokens d'entrée, strictement au-delà.
    pub threshold: i64,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
}

impl Pricing {
    /// Tarif de lecture du cache, multiplicateur par défaut compris.
    pub fn cache_read_rate(&self) -> f64 {
        self.cache_read
            .unwrap_or(self.input * CACHE_MULTIPLIERS.read)
    }
}

/// Un tarif qui n'a plus cours, et le premier jour où il ne s'appliquait plus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormerRate {
    /// Date ISO, `AAAA-MM-JJ`, à minuit UTC. EXCLUE : ce jour-là, le tarif
    /// suivant s'applique déjà.
    pub until: String,
    pub pricing: Pricing,
}

impl FormerRate {
    /// `None` pour une date illisible — un réglage retouché à la main — qui
    /// écarte l'entrée plutôt que de l'appliquer à tout l'historique.
    fn until_ms(&self) -> Option<i64> {
        let day = chrono::NaiveDate::parse_from_str(&self.until, "%Y-%m-%d").ok()?;
        Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub id: String,
    pub label: String,
    pub provider: String,
    pub family: String,
    /// `None` quand aucun tarif n'est connu. Distinct d'un tarif nul : voir
    /// [`crate::pricing::cost`], qui refuse de faire passer l'inconnu pour la
    /// gratuité.
    pub pricing: Option<Pricing>,
    /// Les tarifs antérieurs et leur échéance en millisecondes, du plus ancien
    /// au plus récent. Vide tant que le prix n'a jamais bougé.
    #[serde(skip)]
    pub former: Vec<(i64, Pricing)>,
    pub context: Option<i64>,
    pub params: ParamProfile,
}

impl Model {
    /// Le rang de la période tarifaire d'un instant. `former.len()` désigne le
    /// tarif en cours.
    pub fn rate_period(&self, ts: i64) -> usize {
        self.former.iter().filter(|(until, _)| *until <= ts).count()
    }

    /// Le tarif d'une période.
    pub fn period_pricing(&self, period: usize) -> Option<Pricing> {
        self.former.get(period).map(|(_, p)| *p).or(self.pricing)
    }

    /// Le tarif en vigueur à un instant.
    pub fn pricing_at(&self, ts: i64) -> Option<Pricing> {
        self.period_pricing(self.rate_period(ts))
    }
}

fn dated<'a>(rates: impl Iterator<Item = &'a FormerRate>) -> Vec<(i64, Pricing)> {
    let mut out: Vec<(i64, Pricing)> = rates
        .filter_map(|r| Some((r.until_ms()?, r.pricing)))
        .collect();
    out.sort_by_key(|(until, _)| *until);
    out
}

// Le raisonnement est le même pour toute la gamme fermée : on l'écrit une
// fois. Les familles qui ont un argument supplémentaire (le tarif, pour les
// extrêmes de gamme) le préfixent.
const BASIS_CLOSED: &str = "Aucune publication du fournisseur. Fourchette bornée par la vitesse de génération observée (50-100 tokens/s), inatteignable en dense à cette échelle, et par le tarif relatif aux modèles de la même famille.";

fn profile(
    total: Range,
    active: Range,
    confidence: Confidence,
    source: ParamSource,
    basis: String,
) -> ParamProfile {
    ParamProfile {
        total,
        active,
        confidence,
        source,
        basis,
    }
}

fn closed(total: Range, active: Range, prefix: Option<&str>) -> ParamProfile {
    let basis = match prefix {
        Some(p) => format!("{p} {BASIS_CLOSED}"),
        None => BASIS_CLOSED.to_string(),
    };
    profile(
        total,
        active,
        Confidence::Estimated,
        ParamSource::InferredFromBehaviour,
        basis,
    )
}

/// Profils de paramètres par famille.
///
/// Les modèles frontière actuels sont, selon toute vraisemblance, des
/// mixture-of-experts : le nombre de paramètres ACTIFS par token est très
/// inférieur au total. C'est ce qui explique leurs vitesses de génération
/// observées, impossibles à atteindre en dense à cette échelle. Les
/// fourchettes restent larges, à dessein.
pub static PARAM_PROFILES: LazyLock<HashMap<&'static str, ParamProfile>> = LazyLock::new(|| {
    HashMap::from([
        (
            "claude-fable",
            closed(
                Range::new(400.0, 1200.0),
                Range::new(60.0, 250.0),
                Some("Modèle le plus cher de la gamme Anthropic (10/50 USD par Mtok) : borne haute alignée sur ce tarif."),
            ),
        ),
        ("claude-opus", closed(Range::new(300.0, 800.0), Range::new(40.0, 150.0), None)),
        ("claude-sonnet", closed(Range::new(100.0, 300.0), Range::new(15.0, 60.0), None)),
        (
            "claude-haiku",
            closed(
                Range::new(20.0, 80.0),
                Range::new(5.0, 20.0),
                Some("Modèle rapide et bon marché (1/5 USD par Mtok) : la fourchette suit ce positionnement."),
            ),
        ),
        ("gpt-frontier", closed(Range::new(300.0, 1000.0), Range::new(50.0, 200.0), None)),
        ("gpt-mid", closed(Range::new(100.0, 400.0), Range::new(20.0, 80.0), None)),
        ("gpt-small", closed(Range::new(8.0, 50.0), Range::new(3.0, 20.0), None)),
        (
            "unknown",
            profile(
                Range::new(70.0, 400.0),
                Range::new(15.0, 100.0),
                Confidence::Unknown,
                ParamSource::InferredFromBehaviour,
                "Modèle non répertorié : fourchette délibérément très large, couvrant du petit modèle ouvert au modèle frontière. Toute famille représentant une part notable des tokens d'un livrable doit être ajoutée au registre plutôt que laissée ici.".to_string(),
            ),
        ),
    ])
});

pub fn param_profile(family: &str) -> ParamProfile {
    PARAM_PROFILES
        .get(family)
        .or_else(|| PARAM_PROFILES.get("unknown"))
        .expect("le profil `unknown` est toujours présent")
        .clone()
}

struct Entry {
    pattern: &'static str,
    id: &'static str,
    label: &'static str,
    provider: &'static str,
    family: &'static str,
    pricing: Option<Pricing>,
    context: Option<i64>,
}

const fn price(input: f64, output: f64) -> Option<Pricing> {
    Some(Pricing {
        input,
        output,
        cache_read: None,
        long_prompt: None,
    })
}

/// Un tarif dont la lecture de cache ne suit pas le multiplicateur commun.
const fn price_cached(input: f64, output: f64, cache_read: f64) -> Option<Pricing> {
    Some(Pricing {
        input,
        output,
        cache_read: Some(cache_read),
        long_prompt: None,
    })
}

/// Un tarif à deux étages : `long` est (entrée, sortie, lecture de cache).
const fn price_tiered(
    short: (f64, f64, f64),
    threshold: i64,
    long: (f64, f64, f64),
) -> Option<Pricing> {
    Some(Pricing {
        input: short.0,
        output: short.1,
        cache_read: Some(short.2),
        long_prompt: Some(LongPrompt {
            threshold,
            input: long.0,
            output: long.1,
            cache_read: long.2,
        }),
    })
}

/// Seuil des tarifs « contexte long » d'OpenAI.
const OPENAI_LONG: i64 = 272_000;

/// Jour où les tarifs du registre ont été relus chez les fournisseurs. À
/// avancer à CHAQUE relecture, même si rien n'a bougé : c'est cette date que
/// l'interface montre, et qui déclenche l'avertissement de péremption.
pub const PRICES_READ_ON: &str = "2026-12-19";

/// Au-delà, l'interface prévient : les grilles bougent plusieurs fois par an.
pub const PRICES_STALE_DAYS: i64 = 60;

/// L'âge des tarifs du registre.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PricesAge {
    pub read_on: &'static str,
    pub age_days: i64,
    pub stale: bool,
}

pub fn prices_age(now: i64) -> PricesAge {
    let read = chrono::NaiveDate::parse_from_str(PRICES_READ_ON, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map_or(now, |d| d.and_utc().timestamp_millis());
    let age_days = ((now - read) / 86_400_000).max(0);
    PricesAge {
        read_on: PRICES_READ_ON,
        age_days,
        stale: age_days > PRICES_STALE_DAYS,
    }
}

/// Les tarifs remplacés, par identifiant canonique du registre.
///
/// Quand un prix change, l'ancien VIENT ICI avec la date du changement, et le
/// nouveau prend sa place dans `REGISTRY`. L'historique garde ainsi le prix
/// payé à l'époque. Corriger une erreur de relevé, en revanche, ne laisse rien
/// ici : le prix faux n'a jamais eu cours.
///
/// Vide à ce jour : aucun changement de prix daté n'est publié pour les modèles
/// du registre.
const FORMER_RATES: &[(&str, &str, Pricing)] = &[];

/// Le registre. Tarifs relevés à la date de [`PRICES_READ_ON`] sur
/// platform.claude.com/docs/en/about-claude/pricing et
/// developers.openai.com/api/docs/pricing.
///
/// Une génération ne couvre QUE ses propres identifiants : `claude-opus-5`
/// avalait `claude-opus-5-5` et le chiffrait 77 % trop cher sans rien dire.
/// Une version absente d'ici tombe dans `FAMILIES`, sans tarif.
///
/// Les motifs sont testés DANS L'ORDRE : les entrées les plus
/// spécifiques doivent précéder les plus générales, sinon `claude-opus-4`
/// avalerait `claude-opus-4-5`.
const REGISTRY: &[Entry] = &[
    // ---- Anthropic ---------------------------------------------------------
    Entry {
        pattern: r"^claude-mythos-5-2",
        id: "claude-mythos-5-2",
        label: "Claude Mythos 5.2",
        provider: "anthropic",
        family: "claude-fable",
        pricing: price_cached(8.0, 40.0, 0.2),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-fable-5-2",
        id: "claude-fable-5-2",
        label: "Claude Fable 5.2",
        provider: "anthropic",
        family: "claude-fable",
        pricing: price_cached(8.0, 40.0, 0.2),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-mythos-5-1",
        id: "claude-mythos-5-1",
        label: "Claude Mythos 5.1",
        provider: "anthropic",
        family: "claude-fable",
        pricing: price_cached(10.0, 50.0, 0.25),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-fable-5-1",
        id: "claude-fable-5-1",
        label: "Claude Fable 5.1",
        provider: "anthropic",
        family: "claude-fable",
        pricing: price_cached(10.0, 50.0, 0.25),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-opus-5-5",
        id: "claude-opus-5-5",
        label: "Claude Opus 5.5",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price_cached(4.0, 20.0, 0.2),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-sonnet-5-5",
        id: "claude-sonnet-5-5",
        label: "Claude Sonnet 5.5",
        provider: "anthropic",
        family: "claude-sonnet",
        pricing: price_cached(2.0, 10.0, 0.1),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-haiku-5-5",
        id: "claude-haiku-5-5",
        label: "Claude Haiku 5.5",
        provider: "anthropic",
        family: "claude-haiku",
        pricing: price_tiered((0.1, 0.5, 0.01), 100_000, (0.5, 2.5, 0.05)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-mythos-5($|-20|\[)",
        id: "claude-mythos-5",
        label: "Claude Mythos 5",
        provider: "anthropic",
        family: "claude-fable",
        pricing: price(10.0, 50.0),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-fable-5($|-20|\[)",
        id: "claude-fable-5",
        label: "Claude Fable 5",
        provider: "anthropic",
        family: "claude-fable",
        pricing: price(10.0, 50.0),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-opus-5($|-20|\[)",
        id: "claude-opus-5",
        label: "Claude Opus 5",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price(5.0, 25.0),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-opus-4-8",
        id: "claude-opus-4-8",
        label: "Claude Opus 4.8",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price(5.0, 25.0),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-opus-4-7",
        id: "claude-opus-4-7",
        label: "Claude Opus 4.7",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price(5.0, 25.0),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-opus-4-6",
        id: "claude-opus-4-6",
        label: "Claude Opus 4.6",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price(5.0, 25.0),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-opus-4-5",
        id: "claude-opus-4-5",
        label: "Claude Opus 4.5",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price(5.0, 25.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-opus-4-1",
        id: "claude-opus-4-1",
        label: "Claude Opus 4.1",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price(15.0, 75.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-opus-4($|-0|-20|@|\[)",
        id: "claude-opus-4-0",
        label: "Claude Opus 4",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price(15.0, 75.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-(3-opus|opus-3)",
        id: "claude-3-opus",
        label: "Claude Opus 3",
        provider: "anthropic",
        family: "claude-opus",
        pricing: price(15.0, 75.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-sonnet-5($|-20|\[)",
        id: "claude-sonnet-5",
        label: "Claude Sonnet 5",
        provider: "anthropic",
        family: "claude-sonnet",
        pricing: price(2.0, 10.0),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-sonnet-4-6",
        id: "claude-sonnet-4-6",
        label: "Claude Sonnet 4.6",
        provider: "anthropic",
        family: "claude-sonnet",
        pricing: price(3.0, 15.0),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^claude-sonnet-4-5",
        id: "claude-sonnet-4-5",
        label: "Claude Sonnet 4.5",
        provider: "anthropic",
        family: "claude-sonnet",
        pricing: price(3.0, 15.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-sonnet-4($|-0|-20|@|\[)",
        id: "claude-sonnet-4-0",
        label: "Claude Sonnet 4",
        provider: "anthropic",
        family: "claude-sonnet",
        pricing: price(3.0, 15.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-3-7-sonnet",
        id: "claude-3-7-sonnet",
        label: "Claude Sonnet 3.7",
        provider: "anthropic",
        family: "claude-sonnet",
        pricing: price(3.0, 15.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-3-5-sonnet",
        id: "claude-3-5-sonnet",
        label: "Claude Sonnet 3.5",
        provider: "anthropic",
        family: "claude-sonnet",
        pricing: price(3.0, 15.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-haiku-4-5",
        id: "claude-haiku-4-5",
        label: "Claude Haiku 4.5",
        provider: "anthropic",
        family: "claude-haiku",
        pricing: price(1.0, 5.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-3-5-haiku",
        id: "claude-3-5-haiku",
        label: "Claude Haiku 3.5",
        provider: "anthropic",
        family: "claude-haiku",
        pricing: price(0.8, 4.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^claude-3-haiku",
        id: "claude-3-haiku",
        label: "Claude Haiku 3",
        provider: "anthropic",
        family: "claude-haiku",
        pricing: price(0.25, 1.25),
        context: Some(200_000),
    },
    // ---- OpenAI ------------------------------------------------------------
    Entry {
        pattern: r"^gpt-6\.3-astra",
        id: "gpt-6.3-astra",
        label: "GPT-6.3 Astra",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((8.0, 40.0, 0.4), OPENAI_LONG, (16.0, 60.0, 0.8)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-6\.2-astra",
        id: "gpt-6.2-astra",
        label: "GPT-6.2 Astra",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((8.0, 40.0, 0.4), OPENAI_LONG, (16.0, 60.0, 0.8)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-6\.2-sol",
        id: "gpt-6.2-sol",
        label: "GPT-6.2 Sol",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((2.0, 10.0, 0.1), OPENAI_LONG, (4.0, 15.0, 0.2)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-6\.1-sol",
        id: "gpt-6.1-sol",
        label: "GPT-6.1 Sol",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((2.0, 10.0, 0.1), OPENAI_LONG, (4.0, 15.0, 0.2)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-6\.1-terra",
        id: "gpt-6.1-terra",
        label: "GPT-6.1 Terra",
        provider: "openai",
        family: "gpt-mid",
        pricing: price_tiered((1.0, 5.0, 0.05), OPENAI_LONG, (2.0, 7.5, 0.1)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-6-astra",
        id: "gpt-6-astra",
        label: "GPT-6 Astra",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((10.0, 50.0, 1.0), OPENAI_LONG, (20.0, 75.0, 2.0)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-6-sol",
        id: "gpt-6-sol",
        label: "GPT-6 Sol",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((2.0, 10.0, 0.2), OPENAI_LONG, (4.0, 15.0, 0.4)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-6-luna",
        id: "gpt-6-luna",
        label: "GPT-6 Luna",
        provider: "openai",
        family: "gpt-small",
        pricing: price_tiered((0.1, 0.5, 0.01), OPENAI_LONG, (0.2, 0.75, 0.02)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-5\.6-sol",
        id: "gpt-5.6-sol",
        label: "GPT-5.6 Sol",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((5.0, 30.0, 0.5), OPENAI_LONG, (10.0, 45.0, 1.0)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-5\.6-terra",
        id: "gpt-5.6-terra",
        label: "GPT-5.6 Terra",
        provider: "openai",
        family: "gpt-mid",
        pricing: price_tiered((2.0, 12.0, 0.2), OPENAI_LONG, (4.0, 18.0, 0.4)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-5\.6-luna",
        id: "gpt-5.6-luna",
        label: "GPT-5.6 Luna",
        provider: "openai",
        family: "gpt-small",
        pricing: price_tiered((0.2, 1.2, 0.02), OPENAI_LONG, (0.4, 1.8, 0.04)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-5\.5($|-20)",
        id: "gpt-5.5",
        label: "GPT-5.5",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((5.0, 30.0, 0.5), OPENAI_LONG, (10.0, 45.0, 1.0)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-5\.4-mini",
        id: "gpt-5.4-mini",
        label: "GPT-5.4 mini",
        provider: "openai",
        family: "gpt-small",
        pricing: price(0.75, 4.5),
        context: Some(400_000),
    },
    Entry {
        pattern: r"^gpt-5\.4($|-20)",
        id: "gpt-5.4",
        label: "GPT-5.4",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price_tiered((2.5, 15.0, 0.25), OPENAI_LONG, (5.0, 22.5, 0.5)),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-5\.2($|-20|-codex)",
        id: "gpt-5.2",
        label: "GPT-5.2",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price(1.75, 14.0),
        context: Some(400_000),
    },
    Entry {
        pattern: r"^gpt-5\.1($|-20|-codex$)",
        id: "gpt-5.1",
        label: "GPT-5.1",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price(1.25, 10.0),
        context: Some(400_000),
    },
    Entry {
        pattern: r"^gpt-5(-codex)?-mini",
        id: "gpt-5-mini",
        label: "GPT-5 mini",
        provider: "openai",
        family: "gpt-small",
        pricing: price(0.25, 2.0),
        context: Some(400_000),
    },
    Entry {
        pattern: r"^gpt-5($|-20|-codex)",
        id: "gpt-5",
        label: "GPT-5",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price(1.25, 10.0),
        context: Some(400_000),
    },
    Entry {
        pattern: r"^o[34]",
        id: "o3",
        label: "OpenAI o3",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price(2.0, 8.0),
        context: Some(200_000),
    },
    Entry {
        pattern: r"^gpt-4\.1.*mini",
        id: "gpt-4.1-mini",
        label: "GPT-4.1 mini",
        provider: "openai",
        family: "gpt-small",
        pricing: price_cached(0.4, 1.6, 0.1),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-4\.1",
        id: "gpt-4.1",
        label: "GPT-4.1",
        provider: "openai",
        family: "gpt-mid",
        pricing: price_cached(2.0, 8.0, 0.5),
        context: Some(1_000_000),
    },
    Entry {
        pattern: r"^gpt-4o.*mini",
        id: "gpt-4o-mini",
        label: "GPT-4o mini",
        provider: "openai",
        family: "gpt-small",
        pricing: price_cached(0.15, 0.6, 0.075),
        context: Some(128_000),
    },
    Entry {
        pattern: r"^gpt-4o",
        id: "gpt-4o",
        label: "GPT-4o",
        provider: "openai",
        family: "gpt-mid",
        pricing: price_cached(2.5, 10.0, 1.25),
        context: Some(128_000),
    },
    Entry {
        pattern: r"^codex",
        id: "codex",
        label: "Codex",
        provider: "openai",
        family: "gpt-frontier",
        pricing: price(1.25, 10.0),
        context: Some(400_000),
    },
];

/// Les familles reconnues quand la version précise ne l'est pas : le
/// fournisseur et l'ordre de grandeur carbone restent justes, le TARIF reste
/// inconnu. Emprunter celui d'une version voisine donne un chiffre faux que
/// rien ne signale.
const FAMILIES: &[(&str, &str, &str)] = &[
    ("claude-fable", "anthropic", "claude-fable"),
    ("claude-mythos", "anthropic", "claude-fable"),
    ("claude-opus", "anthropic", "claude-opus"),
    ("claude-sonnet", "anthropic", "claude-sonnet"),
    ("claude-haiku", "anthropic", "claude-haiku"),
    ("gpt-", "openai", "gpt-frontier"),
];

static COMPILED: LazyLock<Vec<(Regex, &'static Entry)>> = LazyLock::new(|| {
    REGISTRY
        .iter()
        .map(|e| {
            let re = Regex::new(e.pattern)
                .unwrap_or_else(|err| panic!("motif de registre invalide `{}` : {err}", e.pattern));
            (re, e)
        })
        .collect()
});

/// Identifiant que Claude Code produit lui-même pour ses messages locaux —
/// erreurs, interruptions. Aucun appel réseau : ni coût, ni empreinte.
const SYNTHETIC: &str = "<synthetic>";

/// Surcharge utilisateur d'une entrée du registre, chargée depuis
/// `models.override.json`. Les tarifs bougent plus vite que les versions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOverride {
    pub label: Option<String>,
    pub provider: Option<String>,
    pub family: Option<String>,
    pub pricing: Option<Pricing>,
    /// Les tarifs antérieurs, si celui-ci a changé.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former: Vec<FormerRate>,
    pub context: Option<i64>,
}

fn registry_former(id: &str) -> Vec<(i64, Pricing)> {
    let rates: Vec<FormerRate> = FORMER_RATES
        .iter()
        .filter(|(model, ..)| *model == id)
        .map(|(_, until, pricing)| FormerRate {
            until: until.to_string(),
            pricing: *pricing,
        })
        .collect();
    dated(rates.iter())
}

/// Résout n'importe quelle chaîne de modèle vers un enregistrement canonique.
///
/// Ne rend JAMAIS `None` : un modèle inconnu retombe sur un profil `unknown`
/// explicitement marqué, pour qu'il reste visible dans l'interface plutôt que
/// de disparaître silencieusement des totaux. Un modèle qu'on ne sait pas
/// nommer consomme quand même.
pub fn resolve_model(raw: &str, overrides: Option<&HashMap<String, ModelOverride>>) -> Model {
    let key = if raw.is_empty() {
        "unknown".to_string()
    } else {
        raw.to_lowercase()
    };

    if let Some(ov) = overrides.and_then(|m| m.get(&key)) {
        let family = ov.family.clone().unwrap_or_else(|| "unknown".to_string());
        return Model {
            id: key.clone(),
            label: ov.label.clone().unwrap_or_else(|| key.clone()),
            provider: ov.provider.clone().unwrap_or_else(|| "unknown".to_string()),
            params: param_profile(&family),
            family,
            pricing: ov.pricing,
            former: dated(ov.former.iter()),
            context: ov.context,
        };
    }

    if let Some((_, hit)) = COMPILED.iter().find(|(re, _)| re.is_match(&key)) {
        return Model {
            id: hit.id.to_string(),
            label: hit.label.to_string(),
            provider: hit.provider.to_string(),
            family: hit.family.to_string(),
            pricing: hit.pricing,
            former: registry_former(hit.id),
            context: hit.context,
            params: param_profile(hit.family),
        };
    }

    if key == SYNTHETIC {
        return Model {
            id: key,
            label: "Message local (non facturé)".to_string(),
            provider: "unknown".to_string(),
            family: "unknown".to_string(),
            pricing: price(0.0, 0.0),
            former: Vec::new(),
            context: None,
            params: profile(
                Range::new(0.0, 0.0),
                Range::new(0.0, 0.0),
                Confidence::Disclosed,
                ParamSource::TraceDerived,
                "Message produit localement par le client, sans appel réseau : empreinte nulle par construction, ce n'est pas une estimation.".to_string(),
            ),
        };
    }

    if let Some((_, provider, family)) = FAMILIES.iter().find(|(p, _, _)| key.starts_with(p)) {
        return Model {
            id: key.clone(),
            label: key,
            provider: provider.to_string(),
            family: family.to_string(),
            pricing: None,
            former: Vec::new(),
            context: None,
            params: param_profile(family),
        };
    }

    Model {
        id: key.clone(),
        label: key,
        provider: "unknown".to_string(),
        family: "unknown".to_string(),
        pricing: None,
        former: Vec::new(),
        context: None,
        params: param_profile("unknown"),
    }
}

/// Marque une requête facturée au tarif « prompt long » de son modèle.
///
/// À faire requête par requête, à la collecte : le seuil porte sur UN prompt,
/// et plus rien ne permet de le retrouver une fois les tokens additionnés.
pub fn mark_long_prompt(tokens: &mut Tokens, raw_model: &str, ts: i64) {
    let Some(long) = resolve_model(raw_model, None)
        .pricing_at(ts)
        .and_then(|p| p.long_prompt)
    else {
        return;
    };
    if tokens.input + tokens.cache_read + tokens.cache_write > long.threshold {
        tokens.long = LongPart {
            input: tokens.input,
            output: tokens.output,
            cache_read: tokens.cache_read,
            cache_write5m: tokens.cache_write5m,
            cache_write1h: tokens.cache_write1h,
        };
    }
}
