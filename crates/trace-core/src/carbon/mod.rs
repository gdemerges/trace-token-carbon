//! Estimateur d'empreinte d'inférence LLM.
//!
//! Méthodologie EcoLogits, étendue par TRACE pour prendre en compte les tokens
//! d'entrée et de cache (voir [`factors::PromptCost`]).
//!
//! Tout est calculé DEUX fois, sur la borne basse et la borne haute des
//! paramètres estimés, de la taille des lots et du coût des tokens d'entrée : la
//! sortie est une fourchette, jamais un point. C'est le seul parti honnête — les paramètres
//! des modèles fermés ne sont pas publics.

pub mod factors;
pub mod sources;

use crate::models::{Model, ParamProfile, Range};
use crate::util::Tokens;
use factors::{
    grid, pin_range, provider_infra, BoundPromptCost, Ecologits as E, Hardware, PromptCost,
    Sequential, Water, DEFAULT_GRID_CLOUD, GRID_SENSITIVITY, PROMPT_COST,
};
use serde::Serialize;

/// Réglages qui écrasent les hypothèses par défaut. Tous facultatifs.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub grid_key: Option<String>,
    pub grid_intensity: Option<f64>,
    /// Un PUE forcé écrase la fourchette du fournisseur : c'est un choix
    /// explicite, on ne le noie pas dans une plage.
    pub pue: Option<f64>,
    pub prompt: Option<PromptCost>,
    /// Nombre de requêtes servies ensemble. Sans effet sur un modèle local.
    pub batch: Option<Range>,
    pub params: Option<ParamProfile>,
}

struct Bound {
    energy_wh: f64,
    /// Énergie INFORMATIQUE, hors PUE : c'est à elle que se rapporte le WUE
    /// annoncé par les exploitants, et non à l'énergie au compteur.
    it_energy_wh: f64,
    embodied_g: f64,
    gpu_count: f64,
}

/// Ce qu'un token consomme : l'énergie des GPU, et le temps de GPU qu'il
/// occupe — la clé de répartition du reste du serveur et de la fabrication.
struct TokenCost {
    gpu_wh: f64,
    gpu_s: f64,
}

/// Nombre de GPU mobilisés : une puissance de deux au sein d'un serveur, des
/// serveurs entiers au-delà.
fn batched_gpu_count(needed: f64, per_server: f64) -> f64 {
    if needed <= per_server {
        needed.log2().ceil().exp2().min(per_server)
    } else {
        per_server * (needed / per_server).ceil()
    }
}

/// Un token généré. `batch` absent : une requête à la fois, machine locale.
fn decode_cost(active_params_b: f64, gpu_count: f64, batch: Option<f64>) -> TokenCost {
    match batch {
        // La régression rend l'énergie d'UN GPU, déjà ramenée à une requête du
        // lot ; la latence, elle, est celle du lot entier et se partage.
        Some(b) => TokenCost {
            gpu_wh: gpu_count
                * (E::GPU_ENERGY_ALPHA * (E::GPU_ENERGY_BETA * b).exp() * active_params_b
                    + E::GPU_ENERGY_GAMMA),
            gpu_s: gpu_count
                * (E::LATENCY_ALPHA * active_params_b + E::LATENCY_BETA * b + E::LATENCY_GAMMA)
                / b,
        },
        // Ici la régression rend DÉJÀ l'énergie de l'ensemble des GPU : ne pas
        // la remultiplier par `gpu_count`.
        None => TokenCost {
            gpu_wh: Sequential::GPU_ENERGY_ALPHA * active_params_b + Sequential::GPU_ENERGY_BETA,
            gpu_s: gpu_count
                * (Sequential::LATENCY_ALPHA * active_params_b + Sequential::LATENCY_BETA),
        },
    }
}

/// Un token d'entrée, par bilan de FLOPs. Le nombre de GPU n'intervient pas :
/// répartir le même calcul sur deux fois plus de GPU prend deux fois moins de
/// temps.
fn prefill_cost(active_params_b: f64, mfu: f64, hw: &Hardware) -> TokenCost {
    let gpu_s = 2.0 * active_params_b * 1e9 / (hw.gpu_peak_flops * mfu);
    TokenCost {
        gpu_wh: gpu_s * hw.gpu_power_w / 3600.0,
        gpu_s,
    }
}

/// Énergie et fabrication d'un volume de tokens, pour un jeu d'hypothèses.
fn compute_bound(
    t: &Tokens,
    total_params_b: f64,
    active_params_b: f64,
    prompt: BoundPromptCost,
    pue: f64,
    batch: Option<f64>,
) -> Bound {
    let hw = if batch.is_some() {
        E::HARDWARE
    } else {
        Sequential::HARDWARE
    };
    // Nombre de GPU nécessaires pour héberger les poids quantifiés.
    let required_gb = hw.memory_overhead * total_params_b * hw.quantization_bits / 8.0;
    let needed = (required_gb / hw.gpu_memory_gb).ceil().max(1.0);
    let gpu_count = if batch.is_some() {
        batched_gpu_count(needed, hw.server_gpu_count)
    } else {
        needed
    };

    let decode = decode_cost(active_params_b, gpu_count, batch);
    let prefill = prefill_cost(active_params_b, prompt.mfu, &hw);

    let output = t.output as f64;
    // Écriture et lecture de cache, converties en tokens d'entrée.
    let input = t.input as f64
        + t.cache_write as f64 * prompt.cache_write
        + t.cache_read as f64 * prompt.cache_read;
    let gpu_energy_wh = output * decode.gpu_wh + input * prefill.gpu_wh;
    let gpu_s = output * decode.gpu_s + input * prefill.gpu_s;

    // Le reste du serveur (CPU, RAM, réseau, alimentation) au prorata des GPU.
    let server_energy_wh = gpu_s / 3600.0 * hw.server_power_w / hw.server_gpu_count;
    // Fabrication, amortie sur le temps d'occupation.
    let embodied_kg_per_gpu = hw.server_embodied_kg / hw.server_gpu_count + hw.gpu_embodied_kg;

    // Le PUE couvre le refroidissement et les pertes de distribution.
    let it_energy_wh = gpu_energy_wh + server_energy_wh;
    Bound {
        energy_wh: pue * it_energy_wh,
        it_energy_wh,
        embodied_g: embodied_kg_per_gpu * 1000.0 * gpu_s / hw.lifespan_s,
        gpu_count,
    }
}

/// Milieu géométrique, arithmétique si une borne est nulle. Plus fidèle que
/// l'arithmétique quand les bornes couvrent un ordre de grandeur.
fn mid(a: f64, b: f64) -> f64 {
    if a > 0.0 && b > 0.0 {
        (a * b).sqrt()
    } else {
        (a + b) / 2.0
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Infra {
    pub key: String,
    pub label: String,
    pub hosts: String,
    pub pue: Range,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    #[serde(rename = "gramsCO2e")]
    pub grams_co2e: Range,
    pub energy_wh: Range,
    pub water_l: Range,
    pub usage_g: f64,
    pub embodied_g: f64,
    pub gpu_count: f64,
    pub grid_intensity: f64,
    pub grid_key: String,
    pub grid_label: String,
    pub confidence: crate::models::Confidence,
    pub infra: Infra,
}

/// Estime l'empreinte d'un volume de tokens sur un modèle donné.
pub fn estimate(tokens: &Tokens, model: &Model, opts: &Options) -> Estimate {
    let infra = provider_infra(&model.provider);

    let pue_low = opts.pue.unwrap_or(infra.pue.min);
    let pue_high = opts.pue.unwrap_or(infra.pue.max);

    let grid_key = opts
        .grid_key
        .clone()
        .unwrap_or_else(|| infra.grid_key.to_string());
    let resolved = grid(&grid_key).or_else(|| grid(DEFAULT_GRID_CLOUD));
    let grid_intensity = opts
        .grid_intensity
        .unwrap_or_else(|| resolved.as_ref().map(|g| g.value).unwrap_or(0.0));
    let grid_label = grid(&grid_key)
        .map(|g| g.label)
        .unwrap_or_else(|| "Personnalisé".to_string());

    let prompt = opts.prompt.unwrap_or(PROMPT_COST);
    let batch = (!infra.sequential).then(|| opts.batch.unwrap_or(E::BATCH_SIZE));
    let p = opts.params.clone().unwrap_or_else(|| model.params.clone());

    // Un grand lot se partage mieux : c'est lui qui donne la borne basse.
    let low = compute_bound(
        tokens,
        p.total.min,
        p.active.min,
        prompt.low(),
        pue_low,
        batch.map(|b| b.max),
    );
    let high = compute_bound(
        tokens,
        p.total.max,
        p.active.max,
        prompt.high(),
        pue_high,
        batch.map(|b| b.min),
    );

    let to_grams = |b: &Bound| (b.energy_wh / 1000.0) * grid_intensity + b.embodied_g;

    // L'eau de refroidissement se rapporte à l'énergie informatique — c'est la
    // définition du WUE — la production d'électricité à l'énergie au compteur.
    let to_water = |b: &Bound, wue: f64, offsite: f64| {
        (b.it_energy_wh / 1000.0) * wue + (b.energy_wh / 1000.0) * offsite
    };

    let g_min = to_grams(&low);
    let g_max = to_grams(&high);
    let e_min = low.energy_wh;
    let e_max = high.energy_wh;
    let w_min = to_water(&low, infra.wue_l.min, Water::OFFSITE_L_PER_KWH.min);
    let w_max = to_water(&high, infra.wue_l.max, Water::OFFSITE_L_PER_KWH.max);

    let mid_energy = mid(e_min, e_max);

    Estimate {
        grams_co2e: Range {
            min: g_min,
            max: g_max,
            mid: mid(g_min, g_max),
        },
        energy_wh: Range {
            min: e_min,
            max: e_max,
            mid: mid_energy,
        },
        water_l: Range {
            min: w_min,
            max: w_max,
            mid: mid(w_min, w_max),
        },
        usage_g: (mid_energy / 1000.0) * grid_intensity,
        embodied_g: mid(low.embodied_g, high.embodied_g),
        gpu_count: high.gpu_count,
        grid_intensity,
        grid_key,
        grid_label,
        confidence: p.confidence,
        infra: Infra {
            key: model.provider.clone(),
            label: infra.label.clone(),
            hosts: infra.hosts.to_string(),
            pue: infra.pue,
        },
    }
}

/// Somme d'estimations : les fourchettes s'additionnent bornes à bornes.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Total {
    #[serde(rename = "gramsCO2e")]
    pub grams_co2e: Range,
    pub energy_wh: Range,
    pub water_l: Range,
    pub usage_g: f64,
    pub embodied_g: f64,
}

impl Default for Range {
    fn default() -> Self {
        Range {
            min: 0.0,
            max: 0.0,
            mid: 0.0,
        }
    }
}

pub fn sum<'a, I: IntoIterator<Item = &'a Estimate>>(estimates: I) -> Total {
    let mut acc = Total::default();
    for e in estimates {
        acc.grams_co2e.min += e.grams_co2e.min;
        acc.grams_co2e.max += e.grams_co2e.max;
        acc.grams_co2e.mid += e.grams_co2e.mid;
        acc.energy_wh.min += e.energy_wh.min;
        acc.energy_wh.max += e.energy_wh.max;
        acc.energy_wh.mid += e.energy_wh.mid;
        acc.water_l.min += e.water_l.min;
        acc.water_l.max += e.water_l.max;
        acc.water_l.mid += e.water_l.mid;
        acc.usage_g += e.usage_g;
        acc.embodied_g += e.embodied_g;
    }
    acc
}

/// Somme de totaux déjà agrégés — pour recombiner des groupes sans tout
/// réestimer depuis les événements.
pub fn sum_totals<'a, I: IntoIterator<Item = &'a Total>>(totals: I) -> Total {
    let mut acc = Total::default();
    for t in totals {
        acc.grams_co2e.min += t.grams_co2e.min;
        acc.grams_co2e.max += t.grams_co2e.max;
        acc.grams_co2e.mid += t.grams_co2e.mid;
        acc.energy_wh.min += t.energy_wh.min;
        acc.energy_wh.max += t.energy_wh.max;
        acc.energy_wh.mid += t.energy_wh.mid;
        acc.water_l.min += t.water_l.min;
        acc.water_l.max += t.water_l.max;
        acc.water_l.mid += t.water_l.mid;
        acc.usage_g += t.usage_g;
        acc.embodied_g += t.embodied_g;
    }
    acc
}

/// Un couple volume/modèle, l'unité d'entrée des analyses agrégées.
pub struct Pair<'a> {
    pub tokens: Tokens,
    pub model: &'a Model,
}

fn total_for(pairs: &[Pair], opts: &Options) -> Total {
    let all: Vec<Estimate> = pairs
        .iter()
        .map(|p| estimate(&p.tokens, p.model, opts))
        .collect();
    sum(&all)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GridRow {
    pub key: String,
    pub label: String,
    pub intensity: f64,
    #[serde(rename = "gramsCO2e")]
    pub grams_co2e: Range,
    pub ratio: Option<f64>,
}

/// Le même total, recalculé sous plusieurs mix électriques.
///
/// C'est l'hypothèse la plus contestable du calcul — on ne sait pas où tourne
/// l'inférence — donc celle qu'un livrable doit exposer plutôt que masquer
/// derrière un total unique. Quatre mix côte à côte disent d'un coup d'œil ce
/// que vaut le chiffre principal.
pub fn grid_sensitivity(pairs: &[Pair], opts: &Options) -> Vec<GridRow> {
    let reference = total_for(pairs, opts).grams_co2e.mid;
    GRID_SENSITIVITY
        .iter()
        .filter_map(|key| {
            let g = grid(key)?;
            let scoped = Options {
                grid_key: Some((*key).to_string()),
                grid_intensity: None,
                ..opts.clone()
            };
            let total = total_for(pairs, &scoped);
            Some(GridRow {
                key: (*key).to_string(),
                label: g.label,
                intensity: g.value,
                ratio: if reference > 0.0 {
                    Some(total.grams_co2e.mid / reference)
                } else {
                    None
                },
                grams_co2e: total.grams_co2e,
            })
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lever {
    pub key: &'static str,
    pub label: &'static str,
    pub ratio: f64,
    pub note: &'static str,
}

fn pinned_params(p: &ParamProfile) -> ParamProfile {
    ParamProfile {
        total: pin_range(p.total),
        active: pin_range(p.active),
        ..p.clone()
    }
}

/// D'où vient l'incertitude : contribution de chaque levier, isolément.
///
/// On rejoue le calcul en ne laissant varier QU'UN levier à la fois, tous les
/// autres figés sur leur milieu. Le rapport borne haute / borne basse mesure
/// alors ce que ce levier apporte à lui seul. Sans cette décomposition, une
/// fourchette large se lit comme un aveu d'imprécision générale, alors qu'en
/// pratique un seul terme domine — et c'est celui-là qu'il faut aller
/// corriger, ou défendre devant un vérificateur.
///
/// Ce n'est PAS une propagation d'incertitude au sens statistique : les bornes
/// ne sont pas des intervalles de confiance et les leviers ne se composent pas
/// linéairement. C'est une analyse de sensibilité, et elle se lit comme telle.
pub fn uncertainty(pairs: &[Pair], opts: &Options) -> Vec<Lever> {
    // Toutes les hypothèses figées ; chaque levier en libère une.
    let frozen = |m: &Model| Options {
        prompt: Some(PROMPT_COST.pinned()),
        batch: Some(pin_range(E::BATCH_SIZE)),
        params: Some(pinned_params(&m.params)),
        pue: Some(
            opts.pue
                .unwrap_or_else(|| pin_range(provider_infra(&m.provider).pue).mid),
        ),
        ..opts.clone()
    };
    let replay = |vary: &dyn Fn(Options) -> Options| -> Range {
        let all: Vec<Estimate> = pairs
            .iter()
            .map(|p| estimate(&p.tokens, p.model, &vary(frozen(p.model))))
            .collect();
        sum(&all).grams_co2e
    };

    let size = replay(&|o| Options { params: None, ..o });
    let prompt = replay(&|o| Options { prompt: None, ..o });
    let batch = replay(&|o| Options { batch: None, ..o });
    // Le PUE varie entre les bornes du fournisseur, même si l'utilisateur en a
    // forcé un : c'est l'amplitude de l'hypothèse qu'on mesure.
    let infra = replay(&|o| Options { pue: None, ..o });

    // Mix électrique : amplitude sur les mix de l'analyse de sensibilité.
    let grid_mids: Vec<f64> = GRID_SENSITIVITY
        .iter()
        .map(|key| {
            replay(&|o| Options {
                grid_key: Some((*key).to_string()),
                grid_intensity: None,
                ..o
            })
            .mid
        })
        .collect();

    let spread = |min: f64, max: f64| if min > 0.0 { Some(max / min) } else { None };
    let g_min = grid_mids.iter().cloned().fold(f64::INFINITY, f64::min);
    let g_max = grid_mids.iter().cloned().fold(f64::NEG_INFINITY, f64::max);

    let mut levers: Vec<Lever> = [
        ("model", "Taille des modèles", spread(size.min, size.max),
         "Nombre de paramètres totaux et actifs. Aucun fournisseur fermé ne le publie : c'est l'estimation la plus contestable du calcul."),
        ("weights", "Entrée et cache", spread(prompt.min, prompt.max),
         "Coût du prefill et des lectures de cache, par bilan de FLOPs. Dérivation interne TRACE, hors périmètre EcoLogits."),
        ("batch", "Taille des lots", spread(batch.min, batch.max),
         "Nombre de requêtes servies ensemble, de 32 à 128. EcoLogits retient 64 ; aucun fournisseur ne publie la sienne."),
        ("grid", "Mix électrique", spread(g_min, g_max),
         "Amplitude entre la France et la moyenne mondiale. Ce n'est pas une incertitude de mesure mais une hypothèse de localisation."),
        ("infra", "Infrastructure (PUE)", spread(infra.min, infra.max),
         "Rendement du centre de données, entre les bornes annoncées par les exploitants possibles du fournisseur."),
    ]
    .into_iter()
    .filter_map(|(key, label, ratio, note)| ratio.map(|ratio| Lever { key, label, ratio, note }))
    .collect();

    levers.sort_by(|a, b| b.ratio.total_cmp(&a.ratio));
    levers
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EquivalentAmount {
    pub key: &'static str,
    pub label: String,
    pub unit: &'static str,
    pub g_per_unit: f64,
    pub icon: &'static str,
    pub source: &'static str,
    pub note: &'static str,
    pub amount: f64,
}

/// Traduit des grammes de CO2e en équivalents du quotidien.
pub fn equivalents(grams: f64) -> Vec<EquivalentAmount> {
    factors::equivalent_specs()
        .into_iter()
        .map(|e| EquivalentAmount {
            key: e.key,
            label: e.label,
            unit: e.unit,
            g_per_unit: e.g_per_unit,
            icon: e.icon,
            source: e.source,
            note: e.note,
            amount: grams / e.g_per_unit,
        })
        .collect()
}
