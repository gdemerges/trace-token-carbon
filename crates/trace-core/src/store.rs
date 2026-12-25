//! Persistance : préférences utilisateur et index d'indexation incrémentale.
//!
//! Trois exigences ont dicté l'implémentation :
//!
//!  - Écriture atomique. Un rafraîchissement interrompu ne doit pas laisser un
//!    index tronqué qui ferait recompter l'historique depuis zéro — ou pire,
//!    en double. La configuration passe par un fichier temporaire puis
//!    `rename` ; l'index, par une transaction SQLite.
//!  - N'écrire que ce qui change. L'index est une base SQLite dont chaque
//!    cycle ne touche que les lignes ajoutées ou retirées, là où l'ancien
//!    fichier JSON était réécrit en entier.
//!  - Permissions restreintes. L'index porte les noms de projets, les
//!    identifiants de session et la volumétrie. Les clés Admin, elles, ne
//!    sont pas ici du tout : voir `crate::secrets`.

use crate::collectors::{CollectorState, Event, Quota};
use crate::util::{now_ms, Tokens};
use chrono::{Local, TimeZone, Timelike};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

/// Emplacement des fichiers : le répertoire de configuration du système, jamais
/// le dépôt ni le dossier de l'application.
pub fn base_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("TRACE_HOME") {
        return PathBuf::from(home);
    }
    let home = crate::util::home_dir();
    #[cfg(target_os = "macos")]
    {
        home.join("Library")
            .join("Application Support")
            .join("TRACE")
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"))
            .join("TRACE")
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("trace")
    }
}

/// Le dossier est en 0700, et pas seulement les fichiers qu'il contient.
///
/// Sur macOS il hérite du 0700 posé par le système, ce qui masquait le
/// problème ; sous Linux (`~/.config/trace`) le mode par défaut donne 0755, et
/// l'index — qui porte le nom de tous vos projets, vos identifiants de session
/// et votre volumétrie — devenait lisible par n'importe quel compte.
pub fn ensure_dir() -> PathBuf {
    let dir = base_dir();
    let _ = fs::create_dir_all(&dir);
    #[cfg(unix)]
    {
        // Un dossier créé par une version antérieure garde son mode : on le
        // resserre au passage plutôt que d'attendre une réinstallation.
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    dir
}

pub fn config_path() -> PathBuf {
    ensure_dir().join("config.json")
}
pub fn index_path() -> PathBuf {
    ensure_dir().join("index.db")
}
/// L'index des versions antérieures, un seul fichier JSON réécrit en entier à
/// chaque cycle. Relu une dernière fois, puis supprimé une fois versé dans la
/// base.
pub fn legacy_index_path() -> PathBuf {
    ensure_dir().join("index.json")
}
/// Les rapports de dépenses importés dans la vue Équipe. Hors de l'index : voir
/// [`crate::team`].
pub fn team_path() -> PathBuf {
    ensure_dir().join("team.json")
}
pub fn owner_path() -> PathBuf {
    ensure_dir().join("owner.json")
}

/// Écriture atomique : fichier temporaire, permissions, puis `rename`.
pub(crate) fn write_atomic(file: &PathBuf, data: &str, _mode: u32) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    // Le mode à la CRÉATION : posé après coup, il laissait le contenu lisible
    // un instant. Et de nouveau ensuite, pour un temporaire resté là.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(_mode);
    }
    let mut out = opts.open(&tmp)?;
    #[cfg(unix)]
    out.set_permissions(fs::Permissions::from_mode(_mode))?;
    out.write_all(data.as_bytes())?;
    drop(out);
    fs::rename(&tmp, file)
}

fn read_json<T: for<'de> Deserialize<'de>>(file: &PathBuf) -> Option<T> {
    let text = fs::read_to_string(file).ok()?;
    serde_json::from_str(&text).ok()
}

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CarbonConfig {
    pub grid_key: String,
    pub local_grid_key: String,
    pub pue: Option<f64>,
}

impl Default for CarbonConfig {
    fn default() -> Self {
        Self {
            grid_key: "us-average".into(),
            local_grid_key: "france".into(),
            pue: None,
        }
    }
}

/// Provenance d'une limite calibrée à la main.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LimitMeta {
    /// `user` quand l'utilisateur a saisi un pourcentage relevé par `/usage`.
    pub source: Option<String>,
    pub at: Option<i64>,
    pub from_percent: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AlertsConfig {
    pub enabled: bool,
    pub thresholds: Vec<f64>,
    pub projection: bool,
}

impl Default for AlertsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            thresholds: vec![80.0, 95.0],
            projection: true,
        }
    }
}

/// Le prix mensuel des abonnements, en dollars. Absent = pas de comparaison.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subscriptions {
    pub anthropic: Option<f64>,
    pub openai: Option<f64>,
}

/// La vue Équipe. Éteinte par défaut, noms masqués par défaut : elle montre la
/// consommation d'autres personnes, et c'est à l'administrateur de le décider.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamConfig {
    pub enabled: bool,
    pub show_names: bool,
    /// Plafond mensuel par personne, en dollars.
    pub budget_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub version: u32,
    // --- Sources ---
    pub disabled_sources: Vec<String>,
    /// Les clés Admin, telles que lues dans le trousseau. Jamais écrites dans
    /// `config.json` : on les DÉSÉRIALISE encore, pour reprendre celles
    /// qu'une version antérieure y avait laissées en clair, mais on ne les
    /// sérialise plus. Voir `crate::secrets`.
    #[serde(skip_serializing)]
    pub anthropic_admin_key: Option<String>,
    #[serde(skip_serializing)]
    pub openai_admin_key: Option<String>,
    /// La clé `read:analytics` de Claude Enterprise, pour la seule vue Équipe.
    #[serde(skip_serializing)]
    pub claude_analytics_key: Option<String>,
    pub api_lookback_days: i64,
    // --- Carbone ---
    pub carbon: CarbonConfig,
    /// Limites connues de l'utilisateur, en tokens pondérés. Absent = calibrage
    /// automatique.
    pub limits: HashMap<String, f64>,
    /// D'où vient chaque limite, et quand elle a été posée. Séparé de
    /// `limits` pour que celui-ci reste une table de nombres, lisible et
    /// modifiable à la main.
    pub limit_meta: HashMap<String, LimitMeta>,
    pub alerts: AlertsConfig,
    /// Plafond de dépense mensuelle, en dollars, aux tarifs publiés. Absent =
    /// pas de budget : rien n'est calculé, rien n'est affiché.
    pub budget_monthly_usd: Option<f64>,
    pub subscriptions: Subscriptions,
    pub team: TeamConfig,
    // --- Interface ---
    /// `auto` suit la langue du système ; `fr` ou `en` la forcent.
    pub locale: String,
    pub shortcut: String,
    pub launch_at_login: bool,
    /// Un appel au démarrage puis une fois par jour, pour savoir si une version
    /// corrigée existe. Rien n'est téléchargé ni exécuté ; `false` supprime
    /// tout appel.
    pub check_updates: bool,
    pub refresh_interval_sec: u64,
    pub tray_metric: String,
    pub currency: String,
    pub default_range_days: i64,
    /// Assez large pour ne jamais élaguer avant les outils eux-mêmes : Claude
    /// Code purge ses sessions au bout de deux mois environ, Codex garde ses
    /// rollouts bien plus longtemps. C'est la source qui doit limiter
    /// l'historique, pas TRACE.
    pub retention_days: i64,
    /// Au-delà de cette ancienneté, les événements sont repliés en agrégats
    /// horaires. Zéro désactive la compaction.
    pub compact_after_days: i64,
    pub model_overrides: HashMap<String, crate::models::ModelOverride>,
    /// Posé par l'appelant quand il sait ne pas être le processus écrivain.
    #[serde(skip)]
    pub read_only: bool,
    /// Des clés trouvées en clair dans `config.json` n'ont pas pu passer au
    /// trousseau. On les laisse alors où elles étaient plutôt que de les
    /// perdre à la prochaine écriture — sans jamais en AJOUTER de nouvelles.
    #[serde(skip)]
    pub unmigrated_keys: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            disabled_sources: Vec::new(),
            anthropic_admin_key: None,
            openai_admin_key: None,
            claude_analytics_key: None,
            api_lookback_days: 30,
            carbon: CarbonConfig::default(),
            limits: HashMap::new(),
            limit_meta: HashMap::new(),
            alerts: AlertsConfig::default(),
            budget_monthly_usd: None,
            subscriptions: Subscriptions::default(),
            team: TeamConfig::default(),
            locale: "auto".into(),
            shortcut: "CommandOrControl+Alt+T".into(),
            launch_at_login: false,
            check_updates: true,
            refresh_interval_sec: 60,
            tray_metric: "session".into(),
            currency: "USD".into(),
            default_range_days: 30,
            retention_days: 1095,
            compact_after_days: 90,
            model_overrides: HashMap::new(),
            read_only: false,
            unmigrated_keys: false,
        }
    }
}

impl Config {
    pub fn admin_key(&self, provider: &str) -> Option<&str> {
        match provider {
            "anthropic" => self.anthropic_admin_key.as_deref(),
            "openai" => self.openai_admin_key.as_deref(),
            "analytics" => self.claude_analytics_key.as_deref(),
            _ => None,
        }
    }

    fn admin_key_mut(&mut self, provider: &str) -> Option<&mut Option<String>> {
        match provider {
            "anthropic" => Some(&mut self.anthropic_admin_key),
            "openai" => Some(&mut self.openai_admin_key),
            "analytics" => Some(&mut self.claude_analytics_key),
            _ => None,
        }
    }

    /// Reprend les clés d'une autre configuration.
    ///
    /// Une configuration reconstruite depuis son JSON — un correctif venu de
    /// l'interface, par exemple — n'a plus de clés, puisqu'elles ne sont pas
    /// sérialisées. Sans ceci, modifier la langue « effacerait » les clés en
    /// mémoire jusqu'au redémarrage.
    pub fn carry_secrets_from(&mut self, other: &Config) {
        self.anthropic_admin_key = other.anthropic_admin_key.clone();
        self.openai_admin_key = other.openai_admin_key.clone();
        self.claude_analytics_key = other.claude_analytics_key.clone();
        self.unmigrated_keys = other.unmigrated_keys;
    }
}

/// Lit `config.json`. Un fichier illisible est mis de côté avant qu'un réglage
/// modifié ne le remplace par les valeurs par défaut : calibrages, tarifs
/// personnalisés et seuils y sont saisis à la main.
fn read_config() -> Config {
    let path = config_path();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::error!("configuration : lecture impossible : {e}");
            }
            return Config::default();
        }
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        let aside = path.with_extension("unreadable.json");
        // La position suffit : le message de serde citerait une valeur, et une
        // version antérieure laissait des clés dans ce fichier.
        log::error!(
            "configuration illisible (ligne {}), copiée dans {}",
            e.line(),
            aside.display()
        );
        if let Err(e) = write_atomic(&aside, &text, 0o600) {
            log::error!("configuration : copie impossible : {e}");
        }
        Config::default()
    })
}

/// Charge la configuration, chaque champ absent prenant sa valeur par défaut,
/// et les clés depuis le trousseau.
///
/// Une clé encore en clair dans le fichier — écrite par une version
/// antérieure — passe au trousseau, puis le fichier est réécrit sans elle.
pub fn load_config() -> Config {
    let mut config = read_config();
    let mut migrated = false;
    for provider in crate::secrets::PROVIDERS {
        let Some(slot) = config.admin_key_mut(provider) else {
            continue;
        };
        match slot.clone() {
            Some(plain) => match crate::secrets::set(provider, Some(&plain)) {
                Ok(()) => migrated = true,
                Err(e) => {
                    log::warn!("trousseau : la clé {provider} reste dans config.json : {e}");
                    config.unmigrated_keys = true;
                }
            },
            None => *slot = crate::secrets::get(provider),
        }
    }
    if migrated && !config.unmigrated_keys {
        let _ = save_config(&config);
    }
    config
}

/// Écrit la configuration. Les clés n'y figurent pas : elles vont au
/// trousseau par `crate::secrets::set`, seule voie pour en enregistrer une.
pub fn save_config(config: &Config) -> std::io::Result<()> {
    let mut value = serde_json::to_value(config).unwrap_or_else(|_| serde_json::json!({}));
    if config.unmigrated_keys {
        if let Some(obj) = value.as_object_mut() {
            for (field, key) in [
                ("anthropicAdminKey", &config.anthropic_admin_key),
                ("openaiAdminKey", &config.openai_admin_key),
                ("claudeAnalyticsKey", &config.claude_analytics_key),
            ] {
                if let Some(k) = key {
                    obj.insert(field.into(), serde_json::Value::from(k.as_str()));
                }
            }
        }
    }
    let json = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into());
    // 0600 malgré tout : la configuration porte les noms de modèles
    // personnalisés, les calibrages et, dans le cas dégradé ci-dessus, une clé.
    write_atomic(&config_path(), &json, 0o600)
}

// ---------------------------------------------------------------------------
// Propriété de l'index
// ---------------------------------------------------------------------------

/// Un seul processus écrit l'index à la fois.
///
/// L'application et la CLI partagent le même fichier, et toutes deux le
/// relisent, le complètent, puis le réécrivent en entier. Lancer `trace`
/// pendant que l'application tourne faisait s'écraser mutuellement les offsets
/// des collecteurs : la déduplication protégeait les chiffres, mais chaque
/// processus repartait ensuite en relecture complète.
///
/// Un verrou par fichier ne suffirait pas : la fenêtre à protéger n'est pas
/// l'écriture — atomique, quelques millisecondes — mais tout le cycle
/// lecture → collecte → écriture. On désigne donc un propriétaire, qui
/// rafraîchit sa marque à chaque cycle. Les autres lisent l'index sans
/// l'écrire : ils affichent des chiffres justes sans rien dégrader.
pub const OWNER_STALE_MS: i64 = 5 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Owner {
    pid: u32,
    at: i64,
}

/// Se déclare propriétaire de l'index. L'application appelle ceci à chaque cycle.
pub fn claim_ownership(now: i64) -> bool {
    let owner = Owner {
        pid: std::process::id(),
        at: now,
    };
    let json = serde_json::to_string(&owner).unwrap_or_default();
    write_atomic(&owner_path(), &json, 0o600).is_ok()
}

/// Vrai si un AUTRE processus, toujours vivant, tient l'index.
pub fn owned_by_another(now: i64) -> bool {
    let Some(owner) = read_json::<Owner>(&owner_path()) else {
        return false;
    };
    if owner.pid == std::process::id() {
        return false;
    }
    // Marque périmée : le propriétaire a été tué sans relâcher. On ne va pas
    // condamner l'index pour autant.
    if now - owner.at >= OWNER_STALE_MS {
        return false;
    }
    process_alive(owner.pid)
}

/// Le processus existe-t-il encore ?
///
/// Sous Unix, le signal 0 ne tue rien et vérifie seulement l'existence ;
/// `EPERM` signifie que le processus est là mais appartient à un autre
/// utilisateur, ce qui compte comme vivant.
#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if r == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Sous Windows, il n'y a pas de signal 0 : on ouvre une poignée sur le
/// processus et on lit son code de sortie.
///
/// La première version lançait `tasklist` et cherchait le PID dans sa sortie.
/// Deux torts, dont la CI n'a révélé que le premier : elle rendait faux pour
/// un processus bien vivant, et surtout elle lançait un processus externe à
/// CHAQUE cycle de rafraîchissement, puisque la propriété de l'index se
/// vérifie avant chaque écriture.
///
/// Un accès refusé est traité comme une preuve de vie, exactement comme
/// `EPERM` sous Unix : le processus existe, il appartient à un autre compte.
#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// `STILL_ACTIVE`, alias de `STATUS_PENDING` : le code que rend un
    /// processus qui n'a pas encore terminé.
    const STILL_ACTIVE: u32 = 259;

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        ok && code == STILL_ACTIVE
    }
}

pub fn release_ownership() {
    if let Some(owner) = read_json::<Owner>(&owner_path()) {
        if owner.pid == std::process::id() {
            let _ = fs::remove_file(owner_path());
        }
    }
}

// ---------------------------------------------------------------------------
// Index
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Index {
    pub version: u32,
    pub updated_at: i64,
    pub retention_days: i64,
    pub compact_after_days: i64,
    /// Frontière du détail : en deçà, l'index ne porte plus que des agrégats
    /// horaires, et toute requête unitaire relue à nouveau doit être ignorée.
    pub compacted_through: i64,
    pub collectors: HashMap<String, CollectorState>,
    pub events: Vec<Event>,
    pub quota: Vec<Quota>,
    /// Le dernier relevé direct et son éventuel report, persistés pour qu'un
    /// redémarrage ne refrappe pas l'API et n'hérite pas d'une attente muette.
    #[serde(default)]
    pub live: crate::collectors::anthropic_oauth::LiveState,
    /// Les postes dont l'historique a été importé, par identifiant.
    pub machines: BTreeMap<String, crate::history::Machine>,
    /// Signalé à l'appelant quand la rétention a été élargie et que les offsets
    /// ont été remis à zéro. Non persisté.
    #[serde(skip)]
    pub reindexed: bool,
    /// Ce que les collecteurs savaient extraire quand l'index a été écrit.
    pub features: u32,
    /// L'index existe mais n'a pas pu être lu. On travaille alors en mémoire,
    /// et on n'écrit JAMAIS : synchroniser la base sur un index vide en
    /// effacerait tout l'historique que les outils ont déjà purgé.
    #[serde(skip)]
    pub unreadable: bool,
}

pub const INDEX_VERSION: u32 = 2;

/// À incrémenter quand un collecteur apprend à lire un champ de plus : les
/// journaux encore présents sont alors relus une fois, et les événements déjà
/// connus complétés sur place.
///
/// 1 : sous-agents, prompts longs, modèle des tours Codex.
const INDEX_FEATURES: u32 = 1;

fn empty_index() -> Index {
    Index {
        version: INDEX_VERSION,
        features: INDEX_FEATURES,
        ..Index::default()
    }
}

pub fn load_index(config: &Config) -> Index {
    let idx = match read_stored_index() {
        Ok(Some(idx)) => idx,
        Ok(None) => return empty_index(),
        Err(()) => {
            return Index {
                unreadable: true,
                ..empty_index()
            }
        }
    };
    if idx.version != INDEX_VERSION {
        return Index {
            // Écrit par une version plus récente : on n'y touche pas.
            unreadable: idx.version > INDEX_VERSION,
            ..empty_index()
        };
    }
    adapt_index(idx, config)
}

/// Remet les offsets à zéro quand l'index en mémoire ne suffit plus : la
/// rétention s'est élargie, ou les collecteurs lisent davantage qu'avant.
pub fn adapt_index(idx: Index, config: &Config) -> Index {
    // Rétention élargie : l'historique élagué ne reviendra pas tout seul, les
    // collecteurs reprenant leur lecture à un offset. On remet les offsets à
    // zéro pour forcer une relecture complète — quelques centaines de
    // millisecondes, c'est indolore.
    if idx.retention_days < retention(config) || idx.features < INDEX_FEATURES {
        return Index {
            version: INDEX_VERSION,
            collectors: HashMap::new(),
            events: idx.events,
            quota: idx.quota,
            live: idx.live,
            machines: idx.machines,
            // La relecture complète repasserait sur des périodes déjà
            // repliées : la borne de compaction voyage avec l'index pour que
            // la fusion sache écarter ce détail redevenu inutile.
            compacted_through: idx.compacted_through,
            unreadable: idx.unreadable,
            reindexed: true,
            ..Index::default()
        };
    }
    idx
}

/// La rétention, en jours. Zéro ou moins la désactive, comme pour la
/// compaction : prise au mot, elle effacerait tout l'historique.
fn retention(config: &Config) -> i64 {
    if config.retention_days <= 0 {
        i64::MAX
    } else {
        config.retention_days
    }
}

/// L'instant situé `days` jours avant `now`, sans débordement : une valeur
/// démesurée passerait sinon dans le futur, et tout serait élagué.
fn days_before(now: i64, days: i64) -> i64 {
    now.saturating_sub(days.saturating_mul(DAY_MS))
}

pub struct Compacted {
    pub events: Vec<Event>,
    pub compacted_through: i64,
    pub folded: usize,
}

/// Replie les événements anciens en agrégats HORAIRES.
///
/// L'index conserve un enregistrement par requête sur toute la rétention —
/// trois ans par défaut. Or au-delà de quelques semaines, plus aucune vue ne
/// consomme la requête unitaire : série journalière, histogramme horaire,
/// ventilations par modèle et par projet passent toutes par une agrégation.
/// Garder le détail revient à relire et réécrire des dizaines de mégaoctets
/// pour une information que personne ne regarde.
///
/// Pourquoi l'HEURE et non le jour : mesuré sur un index réel, replier à
/// l'heure divise le volume par 46, replier au jour par 98. Le facteur deux
/// gagné coûterait l'histogramme horaire — la vue qui montre les rythmes de
/// travail — et la précision de la série journalière aux frontières de fuseau.
///
/// Ce qui est perdu, et assumé : la session. Un agrégat horaire recouvre
/// plusieurs sessions, on n'en retient donc aucune plutôt que d'en inventer
/// une.
pub fn compact(
    events: Vec<Event>,
    older_than_days: i64,
    now: i64,
    fallback_through: i64,
) -> Compacted {
    if older_than_days <= 0 {
        return Compacted {
            events,
            compacted_through: fallback_through,
            folded: 0,
        };
    }
    // À l'heure ronde, le grain du repli : une borne qui suit l'horloge change à
    // chaque cycle, et avec elle la signature qui évite de réécrire l'index.
    let cutoff = days_before(now, older_than_days).div_euclid(HOUR_MS) * HOUR_MS;
    let (events, folded) = fold_hourly(events, cutoff);
    Compacted {
        events,
        compacted_through: cutoff,
        folded,
    }
}

/// Le repli lui-même : tout ce qui précède `cutoff` passe à l'heure.
pub(crate) fn fold_hourly(events: Vec<Event>, cutoff: i64) -> (Vec<Event>, usize) {
    let mut recent = Vec::new();
    let mut buckets: HashMap<String, Event> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut folded = 0usize;

    for e in events {
        // Un agrégat journalier est déjà replié : le repasser à la moulinette
        // horaire le déplacerait à minuit sans rien gagner.
        if e.ts >= cutoff || e.compacted.as_deref() == Some("day") {
            recent.push(e);
            continue;
        }
        let hour = Local
            .timestamp_millis_opt(e.ts)
            .single()
            .and_then(|d| d.with_minute(0))
            .and_then(|d| d.with_second(0))
            .and_then(|d| d.with_nanosecond(0))
            .map(|d| d.timestamp_millis())
            .unwrap_or(e.ts);
        let key = format!(
            "{hour}\u{0}{}\u{0}{}\u{0}{}\u{0}{}\u{0}{}",
            e.machine.as_deref().unwrap_or(""),
            e.source,
            e.model,
            e.project.as_deref().unwrap_or(""),
            e.subagent
        );

        match buckets.get_mut(&key) {
            Some(b) => {
                folded += 1;
                b.tokens.add(&e.tokens);
                b.requests += if e.requests != 0 { e.requests } else { 1 };
            }
            None => {
                order.push(key.clone());
                buckets.insert(
                    key,
                    Event {
                        ts: hour,
                        source: e.source,
                        model: e.model,
                        project: e.project,
                        session: None,
                        tokens: e.tokens,
                        requests: if e.requests != 0 { e.requests } else { 1 },
                        subagent: e.subagent,
                        compacted: Some("hour".to_string()),
                        machine: e.machine,
                    },
                );
            }
        }
    }

    let mut all: Vec<Event> = if order.is_empty() {
        recent
    } else {
        let mut compacted: Vec<Event> = order
            .into_iter()
            .filter_map(|k| buckets.remove(&k))
            .collect();
        compacted.extend(recent);
        compacted.sort_by_key(|e| e.ts);
        compacted
    };
    all.shrink_to_fit();
    (all, folded)
}

/// Signature bon marché de l'état persistable.
///
/// L'index était réécrit à chaque cycle de 60 s même sans le moindre nouvel
/// événement : 2 Mo × 1440, près de 3 Go écrits par jour pour une application
/// au repos. Ce n'est pas un problème de vitesse — quelques millisecondes —
/// mais d'usure du disque et d'E/S sans objet.
pub fn index_signature(idx: &Index, retention_days: i64) -> String {
    let last = |v: &[Event]| v.last().map(|e| e.ts).unwrap_or(0);
    let last_q = |v: &[Quota]| v.last().map(|q| q.ts).unwrap_or(0);
    // Un agrégat journalier se remplace sans changer ni le nombre d'événements
    // ni leur date : le volume, lui, bouge.
    let volume: i64 = idx.events.iter().map(|e| e.tokens.total).sum();
    let (files, offsets) = idx
        .collectors
        .values()
        .flat_map(|c| c.files.values())
        .fold((0usize, 0u64), |(n, sum), f| (n + 1, sum + f.offset));
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{files}|{offsets}|{}|{}|{}",
        retention_days,
        idx.events.len(),
        volume,
        last(&idx.events),
        idx.quota.len(),
        last_q(&idx.quota),
        idx.compacted_through,
        idx.live.fetched_at,
        idx.live.retry_after,
        to_json(&idx.machines),
    )
}

/// Cache de processus : ce qui a été écrit la dernière fois.
static LAST_SIGNATURE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Réservé aux tests : la signature est un cache de processus.
pub fn reset_signature() {
    if let Ok(mut s) = LAST_SIGNATURE.lock() {
        *s = None;
    }
}

/// Élague, replie, puis écrit — si nous sommes bien le processus qui écrit.
///
/// Rend l'index RETENU : c'est lui, et pas celui d'avant élagage, que
/// l'appelant doit garder en mémoire, sous peine de voir la vue et le fichier
/// diverger au prochain démarrage.
pub fn save_index(idx: Index, config: &Config) -> Index {
    persist_index(idx, config).0
}

/// Pourquoi l'index n'a pas été écrit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotWritten {
    /// Un autre processus le tient, ou cet appelant ne doit pas écrire.
    ReadOnly,
    /// Il existe mais ne se lit pas : on n'écrit jamais par-dessus.
    Unreadable,
    Failed(String),
}

/// [`save_index`], qui dit aussi si l'écriture a eu lieu. Un rafraîchissement
/// s'en passe — le suivant rattrapera — mais pas un import : l'annoncer
/// réussi alors qu'il disparaîtra au redémarrage serait un mensonge.
pub fn persist_index(idx: Index, config: &Config) -> (Index, Result<(), NotWritten>) {
    let now = now_ms();
    let cutoff = days_before(now, retention(config));

    let kept: Vec<Event> = idx.events.into_iter().filter(|e| e.ts >= cutoff).collect();
    let folded = compact(kept, config.compact_after_days, now, idx.compacted_through);

    let trimmed = Index {
        version: INDEX_VERSION,
        updated_at: now,
        // Mémorisée pour détecter un élargissement : les événements déjà
        // élagués ne reviendraient pas d'eux-mêmes, il faut relire les sources.
        retention_days: retention(config),
        compact_after_days: config.compact_after_days,
        compacted_through: idx.compacted_through.max(folded.compacted_through),
        collectors: idx.collectors,
        events: folded.events,
        quota: idx.quota.into_iter().filter(|q| q.ts >= cutoff).collect(),
        live: idx.live,
        machines: idx.machines,
        reindexed: false,
        features: INDEX_FEATURES,
        unreadable: idx.unreadable,
    };
    if trimmed.unreadable {
        return (trimmed, Err(NotWritten::Unreadable));
    }

    let signature = index_signature(&trimmed, config.retention_days);
    {
        let last = LAST_SIGNATURE.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_deref() == Some(signature.as_str()) {
            return (trimmed, Ok(())); // rien n'a bougé
        }
    }
    // Un autre processus tient l'index : on lui laisse la main. Nos chiffres
    // restent justes en mémoire, on cesse simplement de réécrire par-dessus.
    if config.read_only || owned_by_another(now) {
        return (trimmed, Err(NotWritten::ReadOnly));
    }
    let written = match write_db(&trimmed) {
        Ok(()) => {
            if let Ok(mut last) = LAST_SIGNATURE.lock() {
                *last = Some(signature);
            }
            // L'ancien index JSON est désormais dans la base. On le met de
            // côté sans le détruire : il porte des mois que les outils ont
            // purgés, et aucune relecture ne les rendrait.
            let legacy = legacy_index_path();
            if legacy.exists() {
                let mut aside = legacy.with_extension("json.bak");
                if aside.exists() {
                    aside = legacy.with_extension(format!("json.{now}.bak"));
                }
                let _ = fs::rename(&legacy, aside);
            }
            Ok(())
        }
        Err(e) => {
            log::error!("index : écriture impossible : {e}");
            Err(NotWritten::Failed(e.to_string()))
        }
    };
    (trimmed, written)
}

/// L'identifiant de ce poste, tiré au sort à la première demande.
///
/// Pas le nom de la machine : deux « MacBook-Pro » se remplaceraient l'un
/// l'autre à l'import.
pub fn machine_id() -> std::io::Result<String> {
    use std::hash::{BuildHasher, Hasher};
    let path = ensure_dir().join("machine-id");
    match fs::read_to_string(&path) {
        Ok(id) if !id.trim().is_empty() => return Ok(id.trim().to_string()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    // Les clés de `RandomState` viennent de l'aléa du système : assez pour
    // distinguer des postes, sans dépendance de plus.
    let draw = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_i64(now_ms());
        h.write_u32(std::process::id());
        h.finish()
    };
    let id = format!("{:016x}{:016x}", draw(), draw());
    write_atomic(&path, &id, 0o600)?;
    Ok(id)
}

// ---------------------------------------------------------------------------
// Base SQLite
// ---------------------------------------------------------------------------

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS events (id TEXT PRIMARY KEY, ts INTEGER NOT NULL, data TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS events_ts ON events(ts);
CREATE TABLE IF NOT EXISTS quota (id TEXT PRIMARY KEY, ts INTEGER NOT NULL, data TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS cursors (
  source TEXT NOT NULL, path TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY (source, path)
);
";

fn open_db() -> rusqlite::Result<Connection> {
    let path = index_path();
    let conn = Connection::open(&path)?;
    // L'application et la CLI peuvent se croiser : on attend le verrou
    // plutôt que d'échouer au premier conflit.
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    // WAL : un lecteur — la CLI pendant que l'application écrit — ne bloque
    // pas l'écrivain, et réciproquement.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.execute_batch(SCHEMA)?;
    // 0600 comme la configuration : l'index porte l'historique d'usage, les
    // noms de projets et les identifiants de session. SQLite crée ses
    // fichiers `-wal` et `-shm` avec les permissions de la base elle-même.
    #[cfg(unix)]
    {
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(conn)
}

/// Identifiant stable d'un enregistrement : l'empreinte FNV-1a de son JSON.
///
/// Les enregistrements n'ont pas de clé naturelle — un agrégat horaire n'a ni
/// session ni requête. L'empreinte du contenu en tient lieu, et c'est ce qui
/// permet de n'écrire que la DIFFÉRENCE d'un cycle à l'autre : quelques
/// lignes, au lieu de réécrire tout l'historique à chaque minute.
fn fingerprint(data: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Associe un identifiant à chaque ligne. Deux enregistrements identiques
/// restent deux lignes : le second reçoit un suffixe d'occurrence.
fn with_ids(rows: Vec<(i64, String)>) -> Vec<(String, i64, String)> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    rows.into_iter()
        .map(|(ts, data)| {
            let base = fingerprint(&data);
            let n = seen.entry(base.clone()).or_insert(0);
            let id = if *n == 0 { base } else { format!("{base}#{n}") };
            *n += 1;
            (id, ts, data)
        })
        .collect()
}

/// Met une table en conformité avec les lignes voulues, en n'écrivant que
/// ce qui a changé.
///
/// Une ligne que cette version ne sait pas lire reste en place : la lecture l'a
/// écartée, elle manque donc aux lignes voulues sans que personne ne l'ait
/// retirée.
fn sync_rows<T: for<'de> Deserialize<'de>>(
    tx: &Transaction,
    table: &str,
    rows: Vec<(i64, String)>,
) -> rusqlite::Result<()> {
    let wanted = with_ids(rows);
    let existing: HashSet<String> = {
        let mut stmt = tx.prepare(&format!("SELECT id FROM {table}"))?;
        let ids = stmt.query_map([], |r| r.get::<_, String>(0))?;
        ids.collect::<rusqlite::Result<_>>()?
    };
    let wanted_ids: HashSet<&str> = wanted.iter().map(|(id, _, _)| id.as_str()).collect();

    let mut data_of = tx.prepare(&format!("SELECT data FROM {table} WHERE id = ?1"))?;
    let mut delete = tx.prepare(&format!("DELETE FROM {table} WHERE id = ?1"))?;
    for id in existing
        .iter()
        .filter(|id| !wanted_ids.contains(id.as_str()))
    {
        let data: String = data_of.query_row([id], |r| r.get(0))?;
        if serde_json::from_str::<T>(&data).is_ok() {
            delete.execute([id])?;
        }
    }
    let mut insert = tx.prepare(&format!(
        "INSERT INTO {table} (id, ts, data) VALUES (?1, ?2, ?3)"
    ))?;
    for (id, ts, data) in wanted.iter().filter(|(id, _, _)| !existing.contains(id)) {
        insert.execute(params![id, ts, data])?;
    }
    Ok(())
}

/// Les offsets de lecture, une ligne par fichier suivi.
///
/// Ils tenaient dans un seul champ JSON — 400 Ko pour deux cents journaux —
/// réécrit en entier dès qu'UN fichier grossissait.
fn sync_cursors(
    tx: &Transaction,
    collectors: &HashMap<String, CollectorState>,
) -> rusqlite::Result<()> {
    let mut existing: HashMap<(String, String), String> = {
        let mut stmt = tx.prepare("SELECT source, path, data FROM cursors")?;
        let rows = stmt.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut upsert = tx.prepare(
        "INSERT INTO cursors (source, path, data) VALUES (?1, ?2, ?3)
         ON CONFLICT(source, path) DO UPDATE SET data = excluded.data",
    )?;
    for (source, state) in collectors {
        for (path, cursor) in &state.files {
            let data = to_json(cursor);
            if existing.remove(&(source.clone(), path.clone())).as_ref() != Some(&data) {
                upsert.execute(params![source, path, data])?;
            }
        }
    }
    let mut delete = tx.prepare("DELETE FROM cursors WHERE source = ?1 AND path = ?2")?;
    for (source, path) in existing.keys() {
        delete.execute(params![source, path])?;
    }
    Ok(())
}

fn write_db(idx: &Index) -> rusqlite::Result<()> {
    let mut conn = open_db()?;
    // IMMEDIATE : le verrou d'écriture est pris d'entrée, pas au premier
    // INSERT — deux écrivains ne peuvent pas lire le même état puis se
    // contredire.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    {
        let mut meta = tx.prepare(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )?;
        for (k, v) in [
            ("version", idx.version.to_string()),
            ("updatedAt", idx.updated_at.to_string()),
            ("retentionDays", idx.retention_days.to_string()),
            ("compactAfterDays", idx.compact_after_days.to_string()),
            ("compactedThrough", idx.compacted_through.to_string()),
            ("features", idx.features.to_string()),
            (
                "sources",
                to_json(&idx.collectors.keys().collect::<Vec<_>>()),
            ),
            ("live", to_json(&idx.live)),
            ("machines", to_json(&idx.machines)),
        ] {
            meta.execute(params![k, v])?;
        }
    }
    // L'emplacement des offsets avant la table `cursors`.
    tx.execute("DELETE FROM meta WHERE key = 'collectors'", [])?;
    sync_cursors(&tx, &idx.collectors)?;
    sync_rows::<Event>(
        &tx,
        "events",
        idx.events.iter().map(|e| (e.ts, to_json(e))).collect(),
    )?;
    sync_rows::<Quota>(
        &tx,
        "quota",
        idx.quota.iter().map(|q| (q.ts, to_json(q))).collect(),
    )?;
    tx.commit()
}

/// Sérialisation de nos propres types : elle ne peut pas échouer, sauf bogue.
fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// `None` pour une base encore vide : créée, mais dont la première écriture n'a
/// pas abouti. Une base qui a des lignes et pas de version est abîmée.
fn read_db() -> rusqlite::Result<Option<Index>> {
    let conn = open_db()?;
    let meta: HashMap<String, String> = {
        let mut stmt = conn.prepare("SELECT key, value FROM meta")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let Some(version) = meta.get("version").and_then(|v| v.parse().ok()) else {
        let rows: i64 = conn.query_row("SELECT count(*) FROM events", [], |r| r.get(0))?;
        return if rows == 0 && !meta.contains_key("version") {
            Ok(None)
        } else {
            Err(rusqlite::Error::InvalidQuery)
        };
    };
    let num = |k: &str| -> i64 { meta.get(k).and_then(|v| v.parse().ok()).unwrap_or(0) };
    let rows = |table: &str| -> rusqlite::Result<Vec<String>> {
        let mut stmt = conn.prepare(&format!("SELECT data FROM {table} ORDER BY ts, rowid"))?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect()
    };
    // Une ligne illisible — écrite par une version future, par exemple — est
    // écartée seule plutôt que d'invalider tout l'historique.
    let events = rows("events")?
        .iter()
        .filter_map(|d| serde_json::from_str(d).ok())
        .collect();
    let quota = rows("quota")?
        .iter()
        .filter_map(|d| serde_json::from_str(d).ok())
        .collect();
    let json = |k: &str| meta.get(k).map(String::as_str).unwrap_or("");
    let mut collectors: HashMap<String, CollectorState> =
        serde_json::from_str(json("collectors")).unwrap_or_default();
    for source in serde_json::from_str::<Vec<String>>(json("sources")).unwrap_or_default() {
        collectors.entry(source).or_default();
    }
    {
        let mut stmt = conn.prepare("SELECT source, path, data FROM cursors")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (source, path, data) = row?;
            if let Ok(cursor) = serde_json::from_str(&data) {
                collectors
                    .entry(source)
                    .or_default()
                    .files
                    .insert(path, cursor);
            }
        }
    }
    Ok(Some(Index {
        version,
        updated_at: num("updatedAt"),
        retention_days: num("retentionDays"),
        compact_after_days: num("compactAfterDays"),
        compacted_through: num("compactedThrough"),
        collectors,
        events,
        quota,
        live: serde_json::from_str(json("live")).unwrap_or_default(),
        machines: serde_json::from_str(json("machines")).unwrap_or_default(),
        reindexed: false,
        features: num("features") as u32,
        unreadable: false,
    }))
}

/// L'index tel qu'il est stocké : la base, ou à défaut l'ancien index JSON.
///
/// L'ancien fichier n'est pas converti ici — un lecteur n'écrit pas. Il est
/// repris en mémoire, et c'est la prochaine écriture du processus
/// propriétaire qui le verse dans la base puis le supprime.
///
/// `Err` quand un index existe mais ne se lit pas : ce n'est pas la même chose
/// que son absence, et l'appelant ne doit surtout pas écrire par-dessus.
fn read_stored_index() -> Result<Option<Index>, ()> {
    if index_path().exists() {
        match read_db() {
            Ok(Some(idx)) => return Ok(Some(idx)),
            Ok(None) => {} // rien dedans : l'ancien index fait encore foi
            Err(e) => {
                log::error!("index : lecture impossible : {e}");
                return Err(());
            }
        }
    }
    match fs::read_to_string(legacy_index_path()) {
        // Illisible, il sera mis de côté tel quel à la première écriture.
        Ok(text) => Ok(serde_json::from_str(&text).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => {
            log::error!("index : lecture impossible : {e}");
            Err(())
        }
    }
}

/// Somme de tokens vide, exposée pour les appelants qui construisent un index
/// à la main.
pub fn empty_tokens() -> Tokens {
    Tokens::empty()
}
