//! L'historique de plusieurs postes, réuni par un fichier que l'on déplace
//! soi-même.
//!
//! Chaque poste ne lit que ses propres journaux ; les limites, elles, portent
//! sur le compte entier. Un poste EXPORTE donc son historique, un autre
//! l'IMPORTE. Aucun serveur, aucun envoi : le fichier porte les noms des
//! projets, et c'est à l'utilisateur de décider par où il passe.
//!
//! Trois règles :
//!
//!  - Un poste n'exporte que ce qu'il a LUI-MÊME mesuré. Réexporter ce qu'il a
//!    importé ferait compter le même poste deux fois par un chemin détourné.
//!  - Un import REMPLACE le précédent du même poste sur la période qu'il
//!    couvre. Les additionner doublerait tout à chaque mise à jour ; ce qui
//!    précède l'export reste, car les outils l'ont peut-être purgé là-bas.
//!  - Un événement importé ne nourrit AUCUNE jauge : replié à l'heure et vieux
//!    de plusieurs jours, il n'a rien à dire d'une fenêtre de cinq heures.

use crate::aggregate::{group_by, Options};
use crate::collectors::Event;
use crate::i18n::{t, t1};
use crate::provenance::{is_request_grain, meta, UNKNOWN};
use crate::store::{self, Config, Index, NotWritten};
use crate::util::Tokens;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const FORMAT: &str = "trace-history";
const VERSION: u32 = 1;

/// Un fichier déplacé à la main peut être n'importe quoi. Au-delà, ce n'est
/// plus un historique replié à l'heure.
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_TEXT: usize = 400;
/// Borne de vraisemblance, qui garde aussi les sommes loin du débordement.
const MAX_TOKENS: i64 = 1_000_000_000_000;

/// Un poste importé.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    pub name: String,
    pub exported_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryFile {
    format: String,
    version: u32,
    id: String,
    name: String,
    exported_at: i64,
    events: Vec<Event>,
}

/// Ce qu'un import a changé.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub id: String,
    pub name: String,
    pub requests: i64,
    pub from: i64,
}

/// Le nom sous lequel ce poste se présente aux autres.
pub fn machine_name() -> String {
    #[cfg(unix)]
    let raw = {
        let mut buf = [0u8; 256];
        // Un octet de réserve : la norme n'impose pas de zéro final quand le
        // nom est tronqué.
        let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) } == 0;
        let end = buf.iter().position(|b| *b == 0).unwrap_or(0);
        ok.then(|| String::from_utf8_lossy(&buf[..end]).into_owned())
    };
    #[cfg(not(unix))]
    let raw = std::env::var("COMPUTERNAME").ok();

    raw.map(|n| n.trim_end_matches(".local").to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "?".to_string())
}

/// L'historique de CE poste, prêt à être écrit dans un fichier.
pub fn export(events: &[Event], now: i64) -> Result<String, String> {
    let own: Vec<Event> = events
        .iter()
        .filter(|e| e.machine.is_none() && is_request_grain(&e.source))
        .cloned()
        .collect();
    if own.is_empty() {
        return Err(t("history.nothing"));
    }
    // À l'heure : c'est le grain de toutes les vues, et cela laisse les
    // identifiants de session sur le poste.
    let (events, _) = store::fold_hourly(own, i64::MAX);
    let file = HistoryFile {
        format: FORMAT.into(),
        version: VERSION,
        id: store::machine_id().map_err(|e| e.to_string())?,
        name: machine_name(),
        exported_at: now,
        events,
    };
    serde_json::to_string(&file).map_err(|e| e.to_string())
}

fn plausible(tk: &Tokens) -> bool {
    let l = &tk.long;
    let parts = [
        (tk.input, l.input),
        (tk.output, l.output),
        (tk.cache_read, l.cache_read),
        (tk.cache_write5m, l.cache_write5m),
        (tk.cache_write1h, l.cache_write1h),
    ];
    parts
        .iter()
        .all(|(all, long)| (0..=MAX_TOKENS).contains(all) && (0..=*all).contains(long))
        && (0..=MAX_TOKENS).contains(&tk.thinking)
        && tk.cache_write == tk.cache_write5m + tk.cache_write1h
        && tk.total == tk.input + tk.output + tk.cache_read + tk.cache_write
}

fn acceptable(e: &Event, exported_at: i64) -> bool {
    e.ts > 0
        && e.ts <= exported_at
        && is_request_grain(&e.source)
        && meta(&e.source).family != UNKNOWN.family
        && e.model.len() <= MAX_TEXT
        && e.project.as_ref().is_none_or(|p| p.len() <= MAX_TEXT)
        && (0..=MAX_TOKENS).contains(&e.requests)
        && plausible(&e.tokens)
}

fn parse(text: &str, now: i64) -> Result<HistoryFile, String> {
    let unreadable = || t("history.unreadable");
    if text.len() > MAX_BYTES {
        return Err(unreadable());
    }
    // L'en-tête d'abord : un fichier d'une version future mérite mieux que
    // « illisible ».
    let raw: serde_json::Value = serde_json::from_str(text).map_err(|_| unreadable())?;
    if raw["format"] != FORMAT {
        return Err(unreadable());
    }
    if raw["version"].as_u64().is_some_and(|v| v > VERSION.into()) {
        return Err(t("history.newer"));
    }
    let mut file: HistoryFile = serde_json::from_value(raw).map_err(|_| unreadable())?;
    // Le fichier vient d'ailleurs, et ces noms s'affichent aussi au terminal :
    // un caractère de contrôle y piloterait l'affichage.
    let printable = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
    file.name = printable(&file.name).trim().chars().take(80).collect();
    for e in &mut file.events {
        e.model = printable(&e.model);
        e.project = e.project.as_deref().map(printable);
    }
    let id_ok = file.id.len() == 32 && file.id.bytes().all(|b| b.is_ascii_hexdigit());
    // Un jour de marge pour des horloges mal accordées.
    let date_ok = file.exported_at > 0 && file.exported_at <= now + 86_400_000;
    // Tout ou rien : écarter en silence les lignes douteuses donnerait un
    // total faux que rien ne signale.
    if !id_ok
        || !date_ok
        || file.name.is_empty()
        || file.events.is_empty()
        || !file.events.iter().all(|e| acceptable(e, file.exported_at))
    {
        return Err(unreadable());
    }
    Ok(file)
}

fn refusal(e: NotWritten) -> String {
    match e {
        NotWritten::ReadOnly => t("history.readOnly"),
        NotWritten::Unreadable => t("history.indexUnreadable"),
        NotWritten::Failed(e) => e,
    }
}

/// Verse l'historique d'un autre poste dans l'index, et l'écrit.
pub fn import(
    index: &Index,
    config: &Config,
    text: &str,
    now: i64,
) -> Result<(Index, Imported), String> {
    let file = parse(text, now)?;
    if store::machine_id().map_err(|e| e.to_string())? == file.id {
        return Err(t("history.sameMachine"));
    }
    if let Some(known) = index.machines.get(&file.id) {
        if known.exported_at > file.exported_at {
            return Err(t1("history.older", "name", &file.name));
        }
    }

    let incoming: Vec<Event> = file
        .events
        .into_iter()
        .map(|e| Event {
            session: None,
            compacted: Some("hour".into()),
            machine: Some(file.id.clone()),
            ..e
        })
        .collect();
    let from = incoming.iter().map(|e| e.ts).min().unwrap_or(now);
    let imported = Imported {
        id: file.id.clone(),
        name: file.name.clone(),
        requests: incoming.iter().map(|e| e.requests).sum(),
        from,
    };

    let mut next = index.clone();
    next.events
        .retain(|e| e.machine.as_deref() != Some(file.id.as_str()) || e.ts < from);
    next.events.extend(incoming);
    next.events.sort_by_key(|e| e.ts);
    next.machines.insert(
        file.id,
        Machine {
            name: file.name,
            exported_at: file.exported_at,
        },
    );
    let (next, written) = store::persist_index(next, config);
    written.map_err(refusal)?;
    Ok((next, imported))
}

/// Retire un poste importé et tout ce qu'il avait apporté.
pub fn remove(index: &Index, config: &Config, id: &str) -> Result<Index, String> {
    let mut next = index.clone();
    if next.machines.remove(id).is_none() {
        return Err(t("history.unknownMachine"));
    }
    next.events.retain(|e| e.machine.as_deref() != Some(id));
    let (next, written) = store::persist_index(next, config);
    written.map_err(refusal)?;
    Ok(next)
}

/// La part d'un poste dans la période affichée.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineUsage {
    /// Absent pour ce poste-ci.
    pub id: Option<String>,
    pub name: String,
    pub exported_at: Option<i64>,
    pub tokens: i64,
    pub requests: i64,
    #[serde(rename = "costUSD")]
    pub cost_usd: f64,
    pub cost_unknown: bool,
    #[serde(rename = "gramsCO2e")]
    pub grams_co2e: f64,
}

/// Ce poste d'abord, puis chaque poste importé — même muet sur la période : il
/// doit rester visible pour qu'on sache de quand date son dernier import.
pub fn usage(
    events: &[Event],
    machines: &BTreeMap<String, Machine>,
    opts: &Options,
) -> Vec<MachineUsage> {
    if machines.is_empty() {
        return Vec::new();
    }
    let from = opts.from.unwrap_or(i64::MIN);
    let to = opts.to.unwrap_or(i64::MAX);
    let measured: Vec<Event> = events
        .iter()
        .filter(|e| is_request_grain(&e.source) && e.ts >= from && e.ts <= to)
        .cloned()
        .collect();
    let groups = group_by(
        &measured,
        |e| Some(e.machine.clone().unwrap_or_default()),
        opts,
    );
    let row = |id: Option<&String>, name: String, exported_at: Option<i64>| {
        let key = id.map_or("", String::as_str);
        let g = groups.iter().find(|g| g.key == key);
        MachineUsage {
            id: id.cloned(),
            name,
            exported_at,
            tokens: g.map_or(0, |g| g.tokens.total),
            requests: g.map_or(0, |g| g.requests),
            cost_usd: g.map_or(0.0, |g| g.cost_usd),
            cost_unknown: g.is_some_and(|g| g.cost_unknown),
            grams_co2e: g.map_or(0.0, |g| g.carbon.grams_co2e.mid),
        }
    };
    std::iter::once(row(None, machine_name(), None))
        .chain(
            machines
                .iter()
                .map(|(id, m)| row(Some(id), m.name.clone(), Some(m.exported_at))),
        )
        .collect()
}
