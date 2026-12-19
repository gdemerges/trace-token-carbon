//! Registre des sources des facteurs d'émission et des constantes de méthode.
//!
//! Raison d'être : un chiffre carbone n'est opposable que si l'on peut
//! remonter chaque facteur à une publication identifiée, dans une version
//! datée. « 56 g par kWh » n'est pas une donnée — « 56 gCO2e/kWh, Base Carbone
//! ADEME v23.4, mix de consommation France, consultée le 12/03/2026 » en est
//! une. Le premier chiffre se discute, le second se vérifie.
//!
//! D'où le champ `pinned` : il vaut faux tant que la version exacte et la date
//! de consultation n'ont pas été relevées SUR la publication, et la valeur
//! employée retrouvée dedans. Une source non
//! figée reste utilisable dans l'application — l'ordre de grandeur est bon —
//! mais elle ne peut pas partir dans un livrable audité. [`unpinned_sources`]
//! en donne la liste, et un test la garde visible plutôt que de la laisser
//! s'oublier.
//!
//! Ne jamais inventer un numéro de version pour faire propre : une fausse
//! précision de citation est pire qu'une citation absente, parce qu'elle passe
//! la relecture.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: &'static str,
    /// Titre de la publication.
    pub label: &'static str,
    pub publisher: &'static str,
    pub url: &'static str,
    /// Version ou millésime du jeu de données.
    pub version: Option<&'static str>,
    /// Date de consultation, ISO 8601.
    pub consulted_on: Option<&'static str>,
    /// Version ET date relevées sur la publication. Une page que son éditeur
    /// ne versionne pas est figée par sa seule date de consultation.
    pub pinned: bool,
    /// Réserve d'usage, reprise dans le livrable.
    pub note: &'static str,
}

const SOURCES: &[Source] = &[
    Source {
        id: "ecologits",
        label: "Méthodologie d'inférence LLM",
        publisher: "EcoLogits (GenAI Impact)",
        url: "https://ecologits.ai/0.12/methodology/llm_inference/",
        version: Some("0.12"),
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "Constantes relevées dans le code de la version 0.12.0, à une correction postérieure près : au-delà d'un serveur, le nombre de GPU s'arrondit à des serveurs entiers (commit 3d6a6659 du 7 décembre 2026). À relire à chaque version : la méthode a changé de fond en comble en 0.9.",
    },
    Source {
        id: "ecologitsSequential",
        label: "Méthodologie d'inférence LLM, avant le traitement par lots",
        publisher: "EcoLogits (GenAI Impact)",
        url: "https://ecologits.ai/0.8/methodology/llm_inference/",
        version: Some("0.8"),
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "Réservée aux modèles qui tournent sur la machine de l'utilisateur, une requête à la fois. Mesures faites sur A100 : un GPU grand public s'en écarte.",
    },
    Source {
        id: "nvidiaGpu",
        label: "Fiches techniques H100 et A100",
        publisher: "NVIDIA",
        url: "https://www.nvidia.com/en-us/data-center/h100/",
        version: None,
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "Débit crête en demi-précision et puissance maximale, pour le bilan de FLOPs des tokens d'entrée. La page du H100 affiche 1 979 TFLOPS AVEC parcimonie : TRACE retient la moitié, sans parcimonie. Celle de l'A100 donne les deux, 312 et 624. Pages non versionnées.",
    },
    Source {
        id: "ademe",
        label: "Base Carbone",
        publisher: "ADEME",
        url: "https://data.ademe.fr/datasets/base-carboner",
        version: Some("23.6"),
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "Mix de CONSOMMATION (et non de production) pour la France, année 2024 : c'est celui qu'attend un bilan d'entreprise, il intègre les imports. Données mises à jour par l'ADEME le 3 juillet 2025.",
    },
    Source {
        id: "impactCo2",
        label: "Impact CO2, données des usages et de l'alimentation",
        publisher: "ADEME",
        url: "https://impactco2.fr/",
        version: None,
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "Simulateur grand public de l'ADEME. Pour les équivalents de communication seulement, jamais dans le calcul.",
    },
    Source {
        id: "epaEgrid",
        label: "eGRID — Emissions & Generation Resource Integrated Database",
        publisher: "U.S. Environmental Protection Agency",
        url: "https://www.epa.gov/egrid/summary-data",
        version: Some("eGRID2023 rev 2"),
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "Moyenne nationale et sous-régions états-uniennes, données 2023, révision du 12 juin 2025. Facteur de LOCALISATION (location-based) : il ignore les garanties d'origine achetées par les exploitants de centres de données.",
    },
    Source {
        id: "ember",
        label: "Global Electricity Review / Yearly Electricity Data",
        publisher: "Ember",
        url: "https://ember-energy.org/data/yearly-electricity-data/",
        version: Some("données du 2026-12-01"),
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "Intensité de la production totale par zone, année 2025. PRODUCTION et non consommation : les échanges aux frontières n'y sont pas. Le jeu est mis à jour deux fois par mois.",
    },
    Source {
        id: "traceDerived",
        label: "Dérivation interne TRACE (bilan de FLOPs)",
        publisher: "TRACE",
        url: "crates/trace-core/src/carbon/factors.rs",
        version: Some("0.1.0"),
        consulted_on: None,
        pinned: true,
        note: "Estimation d'ingénierie, PAS une mesure. Hors périmètre EcoLogits, assumée comme extension. Le raisonnement complet est en commentaire au point de définition, et les bornes min/max se propagent dans la fourchette.",
    },
    Source {
        id: "providerInfra",
        label: "Rapports environnementaux des exploitants de centres de données",
        publisher: "Amazon Web Services, Google, Microsoft",
        url: "https://sustainability.aboutamazon.com/products-services/aws-cloud",
        version: None,
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "PUE annoncés : AWS 1,14 et Google 1,09 pour 2025, Microsoft 1,17 pour l'exercice 2025 (datacenters.google/efficiency, datacenters.microsoft.com/sustainability/efficiency). Deux réserves : ce sont des moyennes mondiales de flotte, alors que le site qui sert l'inférence est inconnu ; et ce sont des chiffres déclarés, non audités par un tiers.",
    },
    Source {
        id: "providerPricing",
        label: "Grilles tarifaires publiques des fournisseurs",
        publisher: "Anthropic, OpenAI",
        url: "https://platform.claude.com/docs/en/about-claude/pricing",
        version: None,
        consulted_on: Some("2026-12-19"),
        pinned: true,
        note: "Factuel, mais volatil : à revérifier à chaque édition du livrable. Grille d'OpenAI : developers.openai.com/api/docs/pricing.",
    },
    Source {
        id: "inferredFromBehaviour",
        label: "Estimation TRACE par analogie (aucune publication du fournisseur)",
        publisher: "TRACE",
        url: "crates/trace-core/src/models.rs",
        version: Some("0.1.0"),
        consulted_on: None,
        pinned: true,
        note: "Les fournisseurs de modèles fermés ne publient pas leur nombre de paramètres. Les fourchettes sont larges à dessein et constituent la source d'incertitude DOMINANTE du calcul : c'est le point qu'un vérificateur attaquera en premier, et il doit être présenté comme tel.",
    },
];

/// Résout un identifiant de source.
///
/// Rend `None` plutôt qu'un trou silencieux ; les appelants du crate ne
/// passent que des identifiants littéraux, et un test vérifie qu'ils existent
/// tous.
pub fn source(id: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|s| s.id == id)
}

pub fn all() -> &'static [Source] {
    SOURCES
}

/// Citation lisible, pour une note de bas de page.
pub fn cite(id: &str) -> String {
    let Some(s) = source(id) else {
        return format!("Source inconnue : {id}");
    };
    let mut bits = vec![s.publisher.to_string(), s.label.to_string()];
    if let Some(v) = s.version {
        // « v23.6 », mais « eGRID2023 rev 2 » tel quel.
        let numeric = v.starts_with(|c: char| c.is_ascii_digit());
        bits.push(if numeric {
            format!("v{v}")
        } else {
            v.to_string()
        });
    }
    if let Some(d) = s.consulted_on {
        bits.push(format!("consultée le {d}"));
    }
    // L'avertissement se déclenche sur `pinned`, pas sur l'absence de date :
    // une dérivation interne est figée par sa version, elle ne se « consulte »
    // pas.
    if !s.pinned {
        bits.push("version et date de consultation NON RELEVÉES".to_string());
    }
    bits.join(", ")
}

/// Les sources qu'il reste à figer avant qu'un livrable soit opposable.
/// Une liste vide est la condition d'entrée dans un rapport audité.
pub fn unpinned_sources() -> Vec<&'static Source> {
    SOURCES.iter().filter(|s| !s.pinned).collect()
}
