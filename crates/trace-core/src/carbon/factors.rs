//! Constantes de la méthodologie EcoLogits / Boavizta pour l'inférence LLM.
//!
//! Référence : <https://ecologits.ai/0.12/methodology/llm_inference/>
//!
//! Le modèle physique : l'énergie de génération d'un token est approximée
//! linéairement en fonction du nombre de paramètres ACTIFS du modèle — ce qui
//! rend le calcul valable pour un modèle dense comme pour un mixture-of-experts
//! — sur un serveur de 8 GPU H100 qui traite ses requêtes PAR LOTS.
//!
//! Ne pas retoucher ces valeurs à la légère : ce sont elles qui rendent le
//! chiffre affiché citable. Les paramètres réglables par l'utilisateur (mix
//! électrique, PUE) vivent dans la configuration.

use crate::i18n::t;
use crate::models::Range;

/// Le matériel qui sert le modèle, et ce qu'il coûte à fabriquer.
#[derive(Debug, Clone, Copy)]
pub struct Hardware {
    /// Quantification supposée des poids.
    pub quantization_bits: f64,
    /// Marge mémoire au-delà des poids seuls.
    pub memory_overhead: f64,
    pub gpu_memory_gb: f64,
    /// Débit crête en demi-précision [FLOP/s] et puissance [W] d'un GPU :
    /// n'interviennent que dans le bilan du prefill.
    pub gpu_peak_flops: f64,
    pub gpu_power_w: f64,
    pub server_gpu_count: f64,
    /// Consommation du serveur HORS GPU.
    pub server_power_w: f64,
    /// Impacts « embarqués » (fabrication), amortis sur la durée de vie.
    pub gpu_embodied_kg: f64,
    pub server_embodied_kg: f64,
    pub lifespan_s: f64,
}

const YEAR_S: f64 = 365.0 * 24.0 * 3600.0;

/// Constantes EcoLogits 0.12 : un fournisseur de cloud, qui traite par lots.
pub struct Ecologits;

impl Ecologits {
    /// Énergie d'UN GPU par token généré :
    /// `alpha * exp(beta * lot) * paramètres_actifs(Md) + gamma` [Wh].
    /// À multiplier par le nombre de GPU — contrairement à [`Sequential`].
    pub const GPU_ENERGY_ALPHA: f64 = 1.1665273170451914e-6;
    pub const GPU_ENERGY_BETA: f64 = -0.011205921025579175;
    pub const GPU_ENERGY_GAMMA: f64 = 4.052928146734005e-5;

    /// Latence par token généré :
    /// `alpha * paramètres_actifs(Md) + beta * lot + gamma` [s].
    pub const LATENCY_ALPHA: f64 = 6.785088094353663e-4;
    pub const LATENCY_BETA: f64 = 3.119310311688259e-4;
    pub const LATENCY_GAMMA: f64 = 1.9473717579473387e-2;

    /// Nombre de requêtes traitées ensemble. EcoLogits fige 64 ; aucun
    /// fournisseur ne publie le sien, d'où un facteur deux de part et d'autre,
    /// dont 64 reste le milieu géométrique. La régression est calée sur des
    /// lots de 512 au plus.
    pub const BATCH_SIZE: Range = Range::new(32.0, 128.0);

    /// Serveur de référence : AWS p5.48xlarge, 8 GPU H100 80 Go.
    pub const HARDWARE: Hardware = Hardware {
        quantization_bits: 16.0,
        memory_overhead: 1.2,
        gpu_memory_gb: 80.0,
        gpu_peak_flops: 989e12,
        gpu_power_w: 700.0,
        server_gpu_count: 8.0,
        server_power_w: 1200.0,
        gpu_embodied_kg: 273.0,
        server_embodied_kg: 5700.0,
        lifespan_s: 3.0 * YEAR_S,
    };
}

/// Constantes EcoLogits 0.8, sans traitement par lots : un modèle qui tourne
/// sur la machine de l'utilisateur sert une requête à la fois.
///
/// La régression de la 0.12 ne descend pas jusque-là : prolongée à un lot de 1,
/// elle rendrait l'inférence locale bien trop sobre.
pub struct Sequential;

impl Sequential {
    /// Énergie de L'ENSEMBLE des GPU par token généré :
    /// `alpha * paramètres_actifs(Md) + beta` [Wh].
    pub const GPU_ENERGY_ALPHA: f64 = 8.91e-5;
    pub const GPU_ENERGY_BETA: f64 = 1.43e-3;
    /// Latence par token généré : `alpha * paramètres_actifs(Md) + beta` [s].
    pub const LATENCY_ALPHA: f64 = 8.02e-4;
    pub const LATENCY_BETA: f64 = 2.23e-2;

    /// Mesures faites sur A100 ; la mémoire est celle d'un GPU grand public.
    pub const HARDWARE: Hardware = Hardware {
        quantization_bits: 4.0,
        memory_overhead: 1.0,
        gpu_memory_gb: 24.0,
        gpu_peak_flops: 312e12,
        gpu_power_w: 400.0,
        server_gpu_count: 8.0,
        server_power_w: 1000.0,
        gpu_embodied_kg: 143.0,
        server_embodied_kg: 3000.0,
        lifespan_s: 5.0 * YEAR_S,
    };
}

/// Coût des tokens d'ENTRÉE et de cache — extension TRACE, hors périmètre
/// EcoLogits et assumée comme telle.
///
/// EcoLogits ne compte QUE les tokens de sortie. Pour un usage type Claude
/// Code c'est intenable : on observe couramment 300 M de tokens de cache lus
/// pour 500 k tokens générés.
///
/// L'entrée se chiffre en ABSOLU, par un bilan de FLOPs, et non relativement à
/// un token généré : le prefill occupe déjà le GPU à pleine charge, son coût ne
/// baisse donc pas quand le lot grossit, alors que celui du décodage s'y
/// partage. Un ratio figé aurait fait baisser le cache avec le décodage.
///
///  - Entrée : `2 × paramètres actifs` FLOPs par token, divisés par le débit
///    réellement atteint (crête × MFU). Sur H100 à 100 Md de paramètres actifs
///    et 40 % de MFU : 2e11 / 4e14 = 0,5 ms de GPU, soit 0,1 mWh à 700 W.
///  - Écriture de cache : un prefill classique, plus la persistance du KV.
///  - Lecture de cache : le KV est déjà calculé ; restent la lecture mémoire
///    et l'attention, les projections et le FFN sont économisés.
///
/// Ce sont des estimations d'ingénierie, pas des mesures, et l'écart min/max
/// se propage jusqu'à la fourchette affichée.
#[derive(Debug, Clone, Copy)]
pub struct PromptCost {
    /// Part du débit crête réellement atteinte pendant le prefill. Attention
    /// au sens : c'est la borne HAUTE qui donne l'énergie basse.
    pub mfu: Range,
    /// Relatif à un token d'entrée.
    pub cache_write: Range,
    /// Relatif à un token d'entrée.
    pub cache_read: Range,
}

pub const PROMPT_COST: PromptCost = PromptCost {
    mfu: Range::new(0.1, 0.5),
    cache_write: Range::new(1.17, 1.17),
    cache_read: Range::new(0.05, 0.083),
};

/// Les mêmes hypothèses sur une seule borne, pour le calcul d'une extrémité.
#[derive(Debug, Clone, Copy)]
pub struct BoundPromptCost {
    pub mfu: f64,
    pub cache_write: f64,
    pub cache_read: f64,
}

impl PromptCost {
    pub fn low(&self) -> BoundPromptCost {
        BoundPromptCost {
            mfu: self.mfu.max,
            cache_write: self.cache_write.min,
            cache_read: self.cache_read.min,
        }
    }
    pub fn high(&self) -> BoundPromptCost {
        BoundPromptCost {
            mfu: self.mfu.min,
            cache_write: self.cache_write.max,
            cache_read: self.cache_read.max,
        }
    }
    /// Chaque fourchette effondrée sur son milieu géométrique. Sert
    /// exclusivement à l'analyse de sensibilité : mesurer ce qu'un levier
    /// apporte seul suppose de figer tous les autres.
    pub fn pinned(&self) -> Self {
        Self {
            mfu: pin_range(self.mfu),
            cache_write: pin_range(self.cache_write),
            cache_read: pin_range(self.cache_read),
        }
    }
}

/// Effondre une fourchette sur son milieu géométrique — arithmétique si une
/// borne est nulle. Géométrique parce que les bornes couvrent souvent un ordre
/// de grandeur, où la moyenne arithmétique colle à la borne haute.
pub fn pin_range(r: Range) -> Range {
    let v = if r.min > 0.0 && r.max > 0.0 {
        (r.min * r.max).sqrt()
    } else {
        (r.min + r.max) / 2.0
    };
    Range {
        min: v,
        max: v,
        mid: v,
    }
}

/// Infrastructure par fournisseur.
///
/// EcoLogits applique un PUE unique de 1,2 à tout le monde. C'est une moyenne
/// commode, mais elle efface un écart réel : les hyperscalers annoncent 1,09 à
/// 1,20 en moyenne de flotte, quand une colocation ordinaire est plutôt à 1,5.
///
/// Trois réserves, à porter dans tout livrable :
///  1. Ce sont des moyennes annuelles MONDIALES de flotte ; le site précis qui
///     sert une requête n'est pas connu, et un site chaud est bien au-dessus.
///  2. Ce sont des chiffres DÉCLARÉS par les exploitants, non audités.
///  3. Le rattachement d'un fournisseur de modèle à un exploitant de cloud est
///     public dans les grandes lignes, pas la répartition entre eux.
///
/// D'où des FOURCHETTES, jamais un point.
#[derive(Debug, Clone)]
pub struct ProviderInfra {
    pub key: &'static str,
    pub label: String,
    pub hosts: &'static str,
    pub pue: Range,
    /// Eau consommée SUR le site (refroidissement), en litres par kWh
    /// informatique. L'eau hors site dépend du mix et vit dans [`Grid`].
    pub wue_l: Range,
    pub grid_key: &'static str,
    /// Sert une requête à la fois, sans lots : la machine de l'utilisateur.
    pub sequential: bool,
    pub source: &'static str,
    pub basis: &'static str,
}

/// L'infrastructure d'un fournisseur, ou la fourchette la plus ouverte quand
/// il est inconnu — jamais l'hypothèse la plus flatteuse.
pub fn provider_infra(provider: &str) -> ProviderInfra {
    match provider {
        "anthropic" => ProviderInfra {
            key: "anthropic",
            label: "Anthropic".to_string(),
            hosts: "Amazon Web Services, Google Cloud",
            pue: Range::new(1.09, 1.2),
            wue_l: Range::new(0.13, 0.999),
            grid_key: "us-average",
            sequential: false,
            source: "providerInfra",
            basis: "Anthropic sert ses modèles depuis AWS (Trainium) et Google Cloud, qui annoncent pour 2025 une moyenne de flotte de 1,14 et 1,09. La borne basse est celle de Google ; la borne haute, 1,2, est une marge de TRACE pour les sites moins bons que la moyenne, celui qui sert une requête n'étant pas connu.",
        },
        "openai" => ProviderInfra {
            key: "openai",
            label: "OpenAI".to_string(),
            hosts: "Microsoft Azure",
            pue: Range::new(1.12, 1.25),
            wue_l: Range::new(0.569, 0.569),
            grid_key: "us-average",
            sequential: false,
            source: "providerInfra",
            basis: "OpenAI sert ses modèles depuis Azure, dont Microsoft annonce une moyenne de flotte de 1,17 pour l'exercice 2025. Les bornes, 1,12 et 1,25, sont une marge de TRACE pour la dispersion entre régions, celle qui sert une requête n'étant pas connue.",
        },
        "local" => ProviderInfra {
            key: "local",
            label: t("infra.local"),
            hosts: "poste de l'utilisateur",
            pue: Range::new(1.0, 1.1),
            wue_l: Range::new(0.0, 0.0),
            grid_key: "france",
            sequential: true,
            source: "traceDerived",
            basis: "Pas de centre de données : ni refroidissement mécanique dédié (PUE ~ 1) ni consommation d'eau. Un seul GPU grand public de 24 Go, et le mix électrique du domicile et non celui du fournisseur.",
        },
        _ => ProviderInfra {
            key: "unknown",
            label: t("infra.unknown"),
            hosts: "inconnu",
            pue: Range::new(1.2, 1.6),
            wue_l: Range::new(0.2, 1.8),
            grid_key: "world",
            sequential: false,
            source: "traceDerived",
            basis: "Aucun rattachement connu : la fourchette s'ouvre du meilleur hyperscaler à un centre de données de colocation ordinaire (PUE ~ 1,5), et le mix électrique retenu est la moyenne mondiale plutôt qu'une hypothèse de localisation flatteuse.",
        },
    }
}

/// Intensité carbone du réseau, en gCO2eq/kWh.
///
/// Toutes ces valeurs sont des facteurs de LOCALISATION au sens du GHG
/// Protocol : l'intensité physique du réseau qui alimente le site. Elles
/// ignorent délibérément les garanties d'origine et PPA achetés par les
/// exploitants, qui feraient s'effondrer le chiffre en approche market-based.
/// Un bilan complet déclare les deux ; TRACE ne peut calculer que le premier,
/// faute de publication — et c'est aussi le plus conservateur, donc le
/// défendable.
#[derive(Debug, Clone)]
pub struct Grid {
    pub key: &'static str,
    pub label: String,
    pub value: f64,
    /// Eau consommée HORS site pour produire l'électricité, en litres par kWh
    /// au compteur. Elle domine l'eau de refroidissement, et ne suit pas le
    /// carbone : un réseau hydraulique ou nucléaire émet peu mais évapore
    /// beaucoup.
    pub water_l_per_kwh: f64,
    pub source: &'static str,
    pub basis: &'static str,
}

/// Eau hors site, relevée dans EcoLogits 0.12 (données du World Resources
/// Institute). Les régions des États-Unis prennent la valeur du pays ; une zone
/// sans facteur propre prend la moyenne mondiale, comme le fait EcoLogits.
const WATER_US: f64 = 3.1321;
const WATER_WORLD: f64 = 3.908;

/// Clé, gCO2e/kWh, litres d'eau par kWh, source de l'intensité carbone.
///
/// Valeurs relevées le 2026-12-19 :
///  - France : mix moyen de CONSOMMATION 2024 (0,0519 kgCO2e/kWh) ;
///  - Ember : intensité de la production totale, année 2025 ;
///  - eGRID 2023 : taux de CO2e en sortie, convertis de lb/MWh. La moyenne est
///    la ligne « U.S. » (770,9) ; l'Est, la sous-région SRVC, qui couvre la
///    Virginie (596,3) ; l'Ouest, NWPP, qui couvre l'Oregon (635,3). Ce sont les
///    deux plus gros foyers de centres de données de part et d'autre.
const GRID_TABLE: &[(&str, f64, f64, &str)] = &[
    ("france", 51.9, 3.6737, "ademe"),
    ("sweden", 35.6, 6.0315, "ember"),
    ("canada", 191.6, 8.1662, "ember"),
    ("uk", 218.0, 2.329, "ember"),
    ("eu-27", 210.8, WATER_WORLD, "ember"),
    ("us-west", 288.2, WATER_US, "epaEgrid"),
    ("us-east", 270.5, WATER_US, "epaEgrid"),
    ("us-average", 349.7, WATER_US, "epaEgrid"),
    ("germany", 334.1, 1.947, "ember"),
    ("world", 459.0, WATER_WORLD, "ember"),
    ("asia", 546.8, WATER_WORLD, "ember"),
];

pub fn grid(key: &str) -> Option<Grid> {
    GRID_TABLE
        .iter()
        .find(|(k, ..)| *k == key)
        .map(|(k, v, w, s)| Grid {
            key: k,
            label: t(&format!("grid.{k}")),
            value: *v,
            water_l_per_kwh: *w,
            source: s,
            basis: "location-based",
        })
}

pub fn grid_keys() -> Vec<&'static str> {
    GRID_TABLE.iter().map(|(k, ..)| *k).collect()
}

/// Filet de sécurité si un fournisseur n'a pas d'infrastructure connue. En
/// régime normal c'est [`provider_infra`] qui décide de la localisation.
pub const DEFAULT_GRID_CLOUD: &str = "us-average";

/// Les bornes de l'analyse de sensibilité au mix électrique.
///
/// C'est l'hypothèse la plus contestable du calcul — on ne sait pas où tourne
/// l'inférence — et le rapport entre le mix français et le mix asiatique est
/// de près de dix. Tout livrable doit porter cette analyse plutôt qu'un total
/// unique.
pub const GRID_SENSITIVITY: [&str; 4] = ["france", "eu-27", "us-average", "world"];

/// Équivalents parlants, en gCO2eq par unité.
///
/// Chacun porte sa réserve : un équivalent donne une intuition, pas une
/// comparaison rigoureuse. Le périmètre de chaque facteur — usage seul ou
/// cycle de vie, France ou monde — diffère de celui du calcul carbone, et le
/// dire à la ligne évite qu'un lecteur les additionne.
#[derive(Debug, Clone)]
pub struct Equivalent {
    pub key: &'static str,
    pub label: String,
    pub unit: &'static str,
    pub g_per_unit: f64,
    pub icon: &'static str,
    pub source: &'static str,
    pub note: &'static str,
}

/// Un équivalent, avant que son libellé ne soit traduit. Le libellé dépend de
/// la langue courante : il ne peut donc pas vivre dans une constante.
struct EquivalentSpec {
    key: &'static str,
    unit: &'static str,
    g_per_unit: f64,
    icon: &'static str,
    source: &'static str,
    note: &'static str,
}

const EQUIVALENT_TABLE: &[EquivalentSpec] = &[
    EquivalentSpec {
        key: "car",
        unit: "km",
        g_per_unit: 256.0,
        icon: "\u{1F697}",
        source: "ademe",
        note: "Voiture moyenne du parc français en 2023, par kilomètre : carburant, son amont et fabrication du véhicule.",
    },
    EquivalentSpec {
        key: "streaming",
        unit: "h",
        g_per_unit: 13.8,
        icon: "\u{1F4FA}",
        source: "impactCo2",
        note: "Réglages par défaut du simulateur. Très dépendant du terminal, de la définition et du réseau.",
    },
    EquivalentSpec {
        key: "phone",
        unit: "",
        g_per_unit: 1.0,
        icon: "\u{1F50B}",
        source: "traceDerived",
        note: "Une charge complète, soit environ 19 Wh à la prise (batterie de 15 Wh, chargeur à 80 %), sur le mix français. Hors fabrication de l\u{2019}appareil.",
    },
    EquivalentSpec {
        key: "tgv",
        unit: "km",
        g_per_unit: 2.9,
        icon: "\u{1F686}",
        source: "ademe",
        note: "Par voyageur-kilomètre, année 2022 (0,00293 kgCO2e).",
    },
    EquivalentSpec {
        key: "beef",
        unit: "g",
        g_per_unit: 28.0,
        icon: "\u{1F969}",
        source: "impactCo2",
        note: "Viande bovine, du champ à l\u{2019}assiette : cycle de vie complet.",
    },
];

pub fn equivalent_specs() -> Vec<Equivalent> {
    EQUIVALENT_TABLE
        .iter()
        .map(|e| Equivalent {
            key: e.key,
            label: t(&format!("equiv.{}", e.key)),
            unit: e.unit,
            g_per_unit: e.g_per_unit,
            icon: e.icon,
            source: e.source,
            note: e.note,
        })
        .collect()
}

/// Une ligne de l'annexe méthodologique.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorRow {
    pub group: &'static str,
    pub key: String,
    pub value: String,
    pub unit: &'static str,
    pub source: &'static str,
    pub citation: String,
    /// Version et date relevées sur la publication : condition d'entrée dans
    /// un livrable audité.
    pub pinned: bool,
    pub note: String,
}

fn row(
    group: &'static str,
    key: String,
    value: String,
    unit: &'static str,
    source_id: &'static str,
    note: &str,
) -> FactorRow {
    let s = super::sources::source(source_id);
    FactorRow {
        group,
        key,
        value,
        unit,
        source: source_id,
        citation: super::sources::cite(source_id),
        pinned: s.is_some_and(|s| s.pinned),
        note: if note.is_empty() {
            s.map(|s| s.note.to_string()).unwrap_or_default()
        } else {
            note.to_string()
        },
    }
}

const G_METHOD: &str = "Méthode d’inférence";
const G_LOCAL: &str = "Méthode d’inférence, machine locale";
const G_PROMPT: &str = "Tokens d’entrée et de cache";
const G_GRID: &str = "Mix électrique";
const G_INFRA: &str = "Infrastructure du fournisseur";
const G_WATER: &str = "Empreinte eau";
const G_EQUIV: &str = "Équivalent de communication";

/// Tableau des facteurs employés, prêt à être annexé à un rapport : une ligne
/// par constante, avec sa valeur, son unité et sa citation.
///
/// La méthodologie voyage AVEC le chiffre. La construire et ne jamais la
/// montrer reviendrait à demander de croire un total dont aucun terme n'est
/// vérifiable — exactement ce qu'un chiffre carbone ne doit pas être.
///
/// `grid_key` restreint la citation au seul mix effectivement retenu : citer
/// les onze quand le calcul n'en emploie qu'un est la faute qu'un vérificateur
/// relève en premier.
pub fn factor_table(grid_key: Option<&str>) -> Vec<FactorRow> {
    let mut rows = Vec::new();

    let h = Ecologits::HARDWARE;
    let batch = Ecologits::BATCH_SIZE;
    let l = Sequential::HARDWARE;
    let years = |hw: &Hardware| (hw.lifespan_s / YEAR_S).to_string();
    let span = |r: Range| format!("{} – {}", r.min, r.max);

    let method: Vec<(&'static str, &str, String, &'static str, &'static str, &str)> = vec![
        (G_METHOD, "MODEL_QUANTIZATION_BITS", h.quantization_bits.to_string(), "bits", "ecologits",
         "Hypothèse de service en production. Aucun fournisseur fermé ne publie sa quantification ; elle joue sur le nombre de GPU nécessaires, donc sur tout le coût de génération."),
        (G_METHOD, "MEMORY_OVERHEAD", h.memory_overhead.to_string(), "sans dimension", "ecologits",
         "Marge mémoire au-delà des poids."),
        (G_METHOD, "BATCH_SIZE", span(batch), "requêtes", "traceDerived",
         "EcoLogits fige 64, milieu géométrique de la fourchette. L'ouverture d'un facteur deux de part et d'autre est de TRACE : aucun fournisseur ne publie la taille de ses lots."),
        (G_METHOD, "GPU_ENERGY_ALPHA", Ecologits::GPU_ENERGY_ALPHA.to_string(), "Wh/token/Md-paramètres/GPU", "ecologits",
         "Régression EcoLogits sur modèles ouverts (ML.ENERGY, H100, 200 Md de paramètres au plus), extrapolée aux modèles fermés."),
        (G_METHOD, "GPU_ENERGY_BETA", Ecologits::GPU_ENERGY_BETA.to_string(), "par requête du lot", "ecologits",
         "Exposant : plus le lot est grand, moins un token coûte."),
        (G_METHOD, "GPU_ENERGY_GAMMA", Ecologits::GPU_ENERGY_GAMMA.to_string(), "Wh/token/GPU", "ecologits", ""),
        (G_METHOD, "LATENCY_ALPHA", Ecologits::LATENCY_ALPHA.to_string(), "s/token/Md-paramètres", "ecologits", ""),
        (G_METHOD, "LATENCY_BETA", Ecologits::LATENCY_BETA.to_string(), "s/token/requête du lot", "ecologits", ""),
        (G_METHOD, "LATENCY_GAMMA", Ecologits::LATENCY_GAMMA.to_string(), "s/token", "ecologits", ""),
        (G_METHOD, "GPU_MEMORY_GB", h.gpu_memory_gb.to_string(), "Go", "ecologits",
         "Serveur de référence H100 80 Go (AWS p5.48xlarge). Les fournisseurs emploient aussi des TPU, des Trainium et des GPU plus récents, que la méthode ne couvre pas."),
        (G_METHOD, "SERVER_GPU_COUNT", h.server_gpu_count.to_string(), "GPU", "ecologits",
         "Un modèle qui dépasse un serveur en occupe un nombre entier : correction EcoLogits 3d6a6659, postérieure à la 0.12."),
        (G_METHOD, "SERVER_POWER_W", h.server_power_w.to_string(), "W", "ecologits", "Hors GPU."),
        (G_METHOD, "GPU_EMBODIED_GWP_KG", h.gpu_embodied_kg.to_string(), "kgCO2e/GPU", "ecologits",
         "Repris d'EcoLogits, qui le tire de Lees-Perasso et al. (2026). Recoupé le 2026-12-19 avec BoaviztAPI 3.0.0 : 2 300 kg pour les 8 GPU d'un p5.48xlarge, soit 287,5 kg par GPU."),
        (G_METHOD, "SERVER_EMBODIED_GWP_KG", h.server_embodied_kg.to_string(), "kgCO2e/serveur", "ecologits",
         "Hors GPU, repris d'EcoLogits. BoaviztAPI 3.0.0, consultée le 2026-12-19, rend aujourd'hui 2 800 kg hors GPU pour un p5.48xlarge (fourchette 1 536 – 6 099) : la valeur retenue est dans le haut, et majore la part de fabrication."),
        (G_METHOD, "HARDWARE_LIFESPAN", years(&h), "ans", "ecologits",
         "Durée d'amortissement de la fabrication."),
        (G_LOCAL, "GPU_ENERGY_ALPHA", Sequential::GPU_ENERGY_ALPHA.to_string(), "Wh/token/Md-paramètres", "ecologitsSequential", ""),
        (G_LOCAL, "GPU_ENERGY_BETA", Sequential::GPU_ENERGY_BETA.to_string(), "Wh/token", "ecologitsSequential", ""),
        (G_LOCAL, "LATENCY_ALPHA", Sequential::LATENCY_ALPHA.to_string(), "s/token/Md-paramètres", "ecologitsSequential", ""),
        (G_LOCAL, "LATENCY_BETA", Sequential::LATENCY_BETA.to_string(), "s/token", "ecologitsSequential", ""),
        (G_LOCAL, "MODEL_QUANTIZATION_BITS", l.quantization_bits.to_string(), "bits", "ecologitsSequential", ""),
        (G_LOCAL, "GPU_MEMORY_GB", l.gpu_memory_gb.to_string(), "Go", "traceDerived", "GPU grand public."),
        (G_LOCAL, "SERVER_POWER_W", l.server_power_w.to_string(), "W", "ecologitsSequential", "Hors GPU, pour 8 GPU."),
        (G_LOCAL, "GPU_EMBODIED_GWP_KG", l.gpu_embodied_kg.to_string(), "kgCO2e/GPU", "ecologitsSequential", ""),
        (G_LOCAL, "SERVER_EMBODIED_GWP_KG", l.server_embodied_kg.to_string(), "kgCO2e/serveur", "ecologitsSequential", "Hors GPU."),
        (G_LOCAL, "HARDWARE_LIFESPAN", years(&l), "ans", "ecologitsSequential", ""),
        (G_LOCAL, "GPU_PEAK_FLOPS", format!("{:e}", l.gpu_peak_flops), "FLOP/s", "nvidiaGpu", "A100, demi-précision."),
        (G_LOCAL, "GPU_POWER_W", l.gpu_power_w.to_string(), "W", "nvidiaGpu", "A100."),
        (G_PROMPT, "GPU_PEAK_FLOPS", format!("{:e}", h.gpu_peak_flops), "FLOP/s", "nvidiaGpu", "H100 SXM, demi-précision."),
        (G_PROMPT, "GPU_POWER_W", h.gpu_power_w.to_string(), "W", "nvidiaGpu", "H100 SXM."),
        (G_PROMPT, "mfu", span(PROMPT_COST.mfu), "part du débit crête", "traceDerived",
         "Rendement du prefill. La borne haute donne l'énergie la plus basse."),
        (G_PROMPT, "cacheWrite", PROMPT_COST.cache_write.min.to_string(), "équivalent-token d'entrée", "traceDerived",
         "Prefill + persistance du KV."),
        (G_PROMPT, "cacheRead", span(PROMPT_COST.cache_read), "équivalent-token d'entrée", "traceDerived",
         "Lecture mémoire et attention seules ; projections et FFN économisés."),
    ];
    for (group, key, value, unit, source, note) in method {
        rows.push(row(group, key.to_string(), value, unit, source, note));
    }

    // Le mix retenu, et lui seul, quand l'appelant le précise.
    let keys: Vec<&str> = match grid_key {
        Some(k) => vec![k],
        None => grid_keys(),
    };
    for k in keys {
        let Some(g) = grid(k) else { continue };
        rows.push(row(
            G_GRID,
            g.label.clone(),
            g.value.to_string(),
            "gCO2e/kWh",
            g.source,
            &format!("Approche {}.", g.basis),
        ));
        rows.push(row(
            G_WATER,
            format!("{} — eau hors site", g.label),
            g.water_l_per_kwh.to_string(),
            "L/kWh",
            "ecologits",
            "Eau consommée pour produire l'électricité, d'après le World Resources Institute. Les régions des États-Unis prennent la valeur du pays ; l'Union européenne et l'Asie, la moyenne mondiale, faute d'un facteur propre.",
        ));
    }

    for key in ["anthropic", "openai", "local", "unknown"] {
        let i = provider_infra(key);
        rows.push(row(
            G_INFRA,
            format!("{} — PUE", i.label),
            format!("{} – {}", i.pue.min, i.pue.max),
            "sans dimension",
            i.source,
            i.basis,
        ));
        rows.push(row(
            G_INFRA,
            format!("{} — eau sur site", i.label),
            format!("{} – {}", i.wue_l.min, i.wue_l.max),
            "L/kWh",
            match key {
                "anthropic" | "openai" => "ecologits",
                _ => "traceDerived",
            },
            &format!("Hébergement : {}.", i.hosts),
        ));
        if grid_key.is_some() {
            continue; // le mix retenu est déjà cité plus haut
        }
        let label = grid(i.grid_key)
            .map(|g| g.label)
            .unwrap_or_else(|| i.grid_key.to_string());
        rows.push(row(
            G_INFRA,
            format!("{} — mix par défaut", i.label),
            label,
            "zone",
            i.source,
            &format!("Hypothèse de localisation pour {key}."),
        ));
    }

    for e in equivalent_specs() {
        rows.push(row(
            G_EQUIV,
            e.label,
            e.g_per_unit.to_string(),
            "gCO2e/unité",
            e.source,
            e.note,
        ));
    }

    rows
}

/// La table des mix électriques, telle que l'annexe méthodologique l'affiche.
///
/// Sérialisée comme un objet indexé par clé de zone, et non comme une liste :
/// c'est la forme que l'interface lit, et la clé y est aussi l'identifiant.
pub fn grid_table() -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    for key in grid_keys() {
        let Some(g) = grid(key) else { continue };
        out.insert(
            key.to_string(),
            serde_json::json!({
                "label": g.label,
                "value": g.value,
                "source": g.source,
                "basis": g.basis,
            }),
        );
    }
    out
}

/// La table des infrastructures par fournisseur, même forme et même raison.
pub fn provider_table() -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    for key in ["anthropic", "openai", "local", "unknown"] {
        let i = provider_infra(key);
        let mut entry = serde_json::json!({
            "label": i.label,
            "hosts": i.hosts,
            "pue": { "min": i.pue.min, "max": i.pue.max },
            "wueL": { "min": i.wue_l.min, "max": i.wue_l.max },
            "gridKey": i.grid_key,
        });
        // Seule la machine locale porte une mémoire GPU propre : l'omettre
        // ailleurs plutôt que d'écrire un nul que rien ne lirait.
        if i.sequential {
            entry["gpuMemoryGb"] = serde_json::json!(Sequential::HARDWARE.gpu_memory_gb);
        }
        entry["source"] = serde_json::json!(i.source);
        entry["basis"] = serde_json::json!(i.basis);
        out.insert(key.to_string(), entry);
    }
    out
}
