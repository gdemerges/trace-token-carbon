//! La vue Équipe : ce que chaque personne d'une organisation a coûté, mois par
//! mois.
//!
//! Rien n'est installé chez les personnes et rien ne passe par un serveur à
//! nous : les chiffres viennent des fournisseurs, avec les clés de
//! l'administrateur, ou du rapport de dépenses qu'il télécharge lui-même.
//!
//! Ces lignes ne rejoignent JAMAIS l'index. Elles décrivent la même
//! consommation que les journaux locaux de l'administrateur et que les
//! rapports d'organisation : les y verser compterait tout deux fois. Elles
//! portent aussi les noms d'autres gens — ce que les API rendent reste donc en
//! mémoire, et seul un rapport importé à la main est écrit sur le disque.
//!
//! Le mois civil, et non une période glissante : c'est celui des factures, et
//! le seul auquel un rapport de dépenses puisse se rattacher, puisqu'il ne dit
//! pas lui-même quels jours il couvre.

use crate::collectors::billing::{self, has_key, ANTHROPIC, OPENAI};
use crate::i18n::{t, tp};
use crate::models::resolve_model;
use crate::store::{self, Config};
use crate::util::{keyed_agent, parse_flexible_ts};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

/// Claude Enterprise, par sa propre clé.
pub const ENTERPRISE: &str = "claude-enterprise";
/// Le rapport de dépenses de Claude Team ou Enterprise, importé à la main.
pub const REPORT: &str = "claude-report";

const ANALYTICS: &str = "https://api.anthropic.com/v1/organizations/analytics";
const OPENAI_BASE: &str = "https://api.openai.com/v1/organization";
const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PAGES: usize = 200;
/// Les mois proposés : l'API d'Anthropic ne remonte pas au-delà d'un an.
const MONTHS: u32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Person,
    /// Une clé d'API ou un compte de service : personne derrière, mais une
    /// dépense quand même.
    Service,
    /// Ce que le fournisseur ne rattache à personne.
    Unattributed,
}

/// Un montant ou un volume attribué. Coût et tokens viennent de deux rapports
/// distincts, donc de deux lignes : ce qui manque est `None`, jamais zéro.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    /// L'e-mail en minuscules quand on le connaît : c'est ce qui réunit une
    /// même personne chez deux fournisseurs.
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub model: Option<String>,
    pub tokens: Option<i64>,
    #[serde(rename = "costUSD")]
    pub cost_usd: Option<f64>,
}

/// Ce qu'une source a rendu pour un mois.
#[derive(Debug, Clone, Default)]
pub struct SourceData {
    pub id: String,
    pub lines: Vec<Line>,
    /// La source n'a rien donné.
    pub error: Option<String>,
    /// Elle a donné l'essentiel, pas tout.
    pub warning: Option<String>,
    pub refreshed_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceState {
    pub id: String,
    pub error: Option<String>,
    pub warning: Option<String>,
    pub refreshed_at: Option<i64>,
    /// Laissée de côté : l'API du même compte donne déjà ce mois.
    pub ignored: bool,
    #[serde(rename = "costUSD")]
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelShare {
    pub label: String,
    pub tokens: Option<i64>,
    #[serde(rename = "costUSD")]
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    /// Rang dans sa catégorie : ce qui désigne quelqu'un dont le nom est masqué.
    pub rank: usize,
    /// Absent tant que les noms sont masqués : l'interface ne les reçoit pas.
    pub label: Option<String>,
    pub kind: Kind,
    #[serde(rename = "costUSD")]
    pub cost_usd: Option<f64>,
    pub tokens: Option<i64>,
    pub models: Vec<ModelShare>,
    pub over_budget: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamReport {
    pub month: String,
    pub months: Vec<String>,
    /// Le mois n'est pas fini.
    pub partial: bool,
    pub names_shown: bool,
    #[serde(rename = "budgetUSD")]
    pub budget_usd: Option<f64>,
    #[serde(rename = "costUSD")]
    pub cost_usd: Option<f64>,
    pub tokens: Option<i64>,
    pub people: usize,
    #[serde(rename = "perPersonUSD")]
    pub per_person_usd: Option<f64>,
    pub over_budget: usize,
    pub members: Vec<Member>,
    pub sources: Vec<SourceState>,
}

// ---------------------------------------------------------------------------
// Le mois
// ---------------------------------------------------------------------------

/// Les bornes d'un mois en UTC, la fin ramenée à maintenant pour le mois en
/// cours. `None` pour un mois mal écrit ou à venir.
pub fn bounds(month: &str, now: i64) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    if month.len() != 7 {
        return None;
    }
    let first = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").ok()?;
    let next = first.checked_add_months(chrono::Months::new(1))?;
    let utc = |d: NaiveDate| Some(Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0)?));
    let now = Utc.timestamp_millis_opt(now).single()?;
    let (from, to) = (utc(first)?, utc(next)?);
    (from <= now).then(|| (from, to.min(now)))
}

/// Les mois proposés, le plus récent d'abord.
pub fn months(now: i64) -> Vec<String> {
    let Some(today) = Utc.timestamp_millis_opt(now).single() else {
        return Vec::new();
    };
    let first = today.date_naive().with_day(1).unwrap_or_default();
    (0..MONTHS)
        .filter_map(|n| first.checked_sub_months(chrono::Months::new(n)))
        .map(|d| d.format("%Y-%m").to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// Lecture des API
// ---------------------------------------------------------------------------

/// Suit une pagination jusqu'au bout, ou échoue : un total tronqué sans le
/// dire serait un chiffre faux.
fn pages(
    provider: &str,
    hint: &str,
    cursor: &str,
    build: impl Fn() -> ureq::Request,
    next: impl Fn(&Value) -> Option<String>,
) -> Result<Vec<Value>, String> {
    let mut out: Vec<Value> = Vec::new();
    let mut page: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut req = build();
        if let Some(p) = &page {
            req = req.query(cursor, p);
        }
        let json = billing::fetch(req, provider, hint)?;
        let more = json["has_more"].as_bool() == Some(true);
        let following = next(&json);
        out.push(json);
        match (more, following) {
            (false, _) => return Ok(out),
            (true, Some(p)) => page = Some(p),
            (true, None) => break,
        }
    }
    Err(t("team.error.truncated"))
}

fn next_page(v: &Value) -> Option<String> {
    v["next_page"].as_str().map(str::to_string)
}

fn fetch_anthropic(id: &str, key: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> SourceData {
    let agent = keyed_agent(TIMEOUT);
    let hint = if id == ENTERPRISE {
        "team.hint.analytics"
    } else {
        "api.adminKeyHint.anthropic"
    };
    let stamp = |d: DateTime<Utc>| d.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let read = |what: &str| {
        pages(
            "Anthropic",
            hint,
            "page",
            || {
                agent
                    .get(&format!("{ANALYTICS}/{what}"))
                    .set("x-api-key", key)
                    .set("anthropic-version", "2026-10-21")
                    .set("anthropic-beta", "analytics-usage-cost-2026-08-24")
                    .query("starting_at", &stamp(from))
                    .query("ending_at", &stamp(to))
                    .query("group_by[]", "actor")
                    .query("group_by[]", "model")
                    .query("limit", "1000")
            },
            next_page,
        )
    };
    let mut data = SourceData {
        id: id.to_string(),
        ..SourceData::default()
    };
    match read("cost").and_then(|p| parse_anthropic(&p)) {
        Ok((lines, at)) => {
            data.lines = lines;
            data.refreshed_at = at;
        }
        Err(e) => {
            data.error = Some(e);
            return data;
        }
    }
    match read("usage").and_then(|p| parse_anthropic(&p)) {
        Ok((lines, _)) => data.lines.extend(lines),
        Err(e) => data.warning = Some(tp("team.warn.tokens", &[("error", e)])),
    }
    data
}

fn fetch_openai(key: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> SourceData {
    let agent = keyed_agent(TIMEOUT);
    let auth = format!("Bearer {key}");
    let hint = "api.adminKeyRequired.openai";
    let read = |what: &str, groups: &[&str]| {
        pages(
            "OpenAI",
            hint,
            "page",
            || {
                let mut req = agent
                    .get(&format!("{OPENAI_BASE}/{what}"))
                    .set("Authorization", &auth)
                    .query("start_time", &from.timestamp().to_string())
                    .query("end_time", &to.timestamp().to_string())
                    .query("bucket_width", "1d")
                    .query("limit", "31");
                for g in groups {
                    req = req.query("group_by", g);
                }
                req
            },
            next_page,
        )
    };
    let mut data = SourceData {
        id: OPENAI.to_string(),
        ..SourceData::default()
    };
    let costs = match read("costs", &["user_id"]) {
        Ok(p) => p,
        Err(e) => {
            data.error = Some(e);
            return data;
        }
    };
    let mut warnings = Vec::new();
    // L'usage ne porte que des identifiants : sans l'annuaire, la dépense
    // reste juste, mais une personne ne se reconnaît plus.
    let users = pages(
        "OpenAI",
        hint,
        "after",
        || {
            agent
                .get(&format!("{OPENAI_BASE}/users"))
                .set("Authorization", &auth)
                .query("limit", "100")
        },
        |v| v["last_id"].as_str().map(str::to_string),
    )
    .unwrap_or_else(|e| {
        warnings.push(tp("team.warn.users", &[("error", e)]));
        Vec::new()
    });
    let directory = parse_openai_users(&users);
    match parse_openai_costs(&costs, &directory) {
        Ok(lines) => data.lines = lines,
        Err(e) => {
            data.error = Some(e);
            return data;
        }
    }
    match read("usage/completions", &["user_id", "model"]) {
        Ok(p) => data.lines.extend(parse_openai_usage(&p, &directory)),
        Err(e) => warnings.push(tp("team.warn.tokens", &[("error", e)])),
    }
    data.warning = (!warnings.is_empty()).then(|| warnings.join(" "));
    data
}

/// Interroge les fournisseurs dont une clé est renseignée.
pub fn fetch(config: &Config, month: &str, now: i64) -> Result<Vec<SourceData>, String> {
    let (from, to) = bounds(month, now).ok_or_else(|| t("team.error.month"))?;
    // Les rapports comptent en heures pleines : le premier du mois à minuit
    // passé, il n'y a encore rien à demander.
    if to - from < chrono::Duration::hours(1) {
        return Ok(Vec::new());
    }
    let (admin, analytics, openai) = (
        config.admin_key("anthropic"),
        config.admin_key("analytics"),
        config.admin_key("openai"),
    );
    let mut out = Vec::new();
    if let Some(k) = analytics.filter(|_| has_key(analytics)) {
        out.push(fetch_anthropic(ENTERPRISE, k, from, to));
    }
    // La même clé collée dans les deux champs ne compte pas deux fois.
    if let Some(k) = admin.filter(|_| has_key(admin) && admin != analytics) {
        out.push(fetch_anthropic(ANTHROPIC, k, from, to));
    }
    if let Some(k) = openai.filter(|_| has_key(openai)) {
        out.push(fetch_openai(k, from, to));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Analyse des réponses
// ---------------------------------------------------------------------------

fn text(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Qui : clé de regroupement, libellé, nature.
type Who = (String, String, Kind);

fn unattributed() -> Who {
    (String::new(), String::new(), Kind::Unattributed)
}

fn person(email: Option<&str>, name: Option<&str>, id: Option<&str>) -> Who {
    match email.or(id) {
        Some(key) => (
            key.to_lowercase(),
            email.or(name).unwrap_or(key).to_string(),
            Kind::Person,
        ),
        None => unattributed(),
    }
}

fn anthropic_actor(a: &Value) -> Who {
    match a["type"].as_str() {
        Some("user_actor") => person(
            text(&a["email_address"]),
            text(&a["name"]),
            text(&a["user_id"]),
        ),
        Some(_) => {
            let p = &a["provider"];
            let id = [
                &a["service_account_id"],
                &a["api_key_id"],
                &p["signed_principal"],
                &p["account_id"],
            ]
            .into_iter()
            .find_map(text)
            .map(str::to_string)
            // Une identité d'une forme qu'on ne connaît pas garde sa propre
            // ligne : la ranger avec une autre mêlerait deux dépenses.
            .unwrap_or_else(|| a.to_string());
            (id.clone(), id, Kind::Service)
        }
        None => unattributed(),
    }
}

/// Le montant, en centimes : une chaîne décimale selon la documentation.
fn decimal(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .filter(|n: &f64| n.is_finite())
}

fn only_usd(currency: &Value) -> Result<(), String> {
    match text(currency) {
        Some(c) if !c.eq_ignore_ascii_case("usd") => {
            Err(tp("team.error.currency", &[("currency", c.to_string())]))
        }
        _ => Ok(()),
    }
}

/// Les pages de `/analytics/cost` comme de `/analytics/usage`, et l'heure
/// jusqu'à laquelle elles sont à jour.
pub fn parse_anthropic(pages: &[Value]) -> Result<(Vec<Line>, Option<i64>), String> {
    let mut out = Vec::new();
    let mut at = None;
    for page in pages {
        at = at.or_else(|| parse_flexible_ts(&page["data_refreshed_at"]));
        for row in page["data"].as_array().into_iter().flatten() {
            let (key, label, kind) = anthropic_actor(&row["group"]["actor"]);
            let cost = &row["cost"];
            let cost_usd = if cost.is_object() {
                only_usd(&cost["currency"])?;
                // Un montant illisible fausserait le total en silence.
                Some(decimal(&cost["amount"]).ok_or_else(|| t("team.error.format"))? / 100.0)
            } else {
                None
            };
            let tokens = row["usage"]["total_tokens"].as_i64();
            if cost_usd.unwrap_or(0.0) == 0.0 && tokens.unwrap_or(0) == 0 {
                continue;
            }
            out.push(Line {
                key,
                label,
                kind,
                model: text(&row["group"]["model"]).map(str::to_string),
                tokens,
                cost_usd,
            });
        }
    }
    Ok((out, at))
}

/// Identifiant → e-mail et nom.
type Directory = HashMap<String, (Option<String>, Option<String>, bool)>;

pub fn parse_openai_users(pages: &[Value]) -> Directory {
    pages
        .iter()
        .flat_map(|p| p["data"].as_array().into_iter().flatten())
        .filter_map(|u| {
            Some((
                text(&u["id"])?.to_string(),
                (
                    text(&u["email"]).map(str::to_string),
                    text(&u["name"]).map(str::to_string),
                    u["is_service_account"].as_bool() == Some(true),
                ),
            ))
        })
        .collect()
}

fn openai_actor(id: &Value, users: &Directory) -> Who {
    let Some(id) = text(id) else {
        return unattributed();
    };
    match users.get(id) {
        Some((_, name, true)) => (
            id.to_string(),
            name.clone().unwrap_or_else(|| id.to_string()),
            Kind::Service,
        ),
        Some((email, name, false)) => person(email.as_deref(), name.as_deref(), Some(id)),
        None => person(None, None, Some(id)),
    }
}

fn openai_results(pages: &[Value]) -> impl Iterator<Item = &Value> {
    pages
        .iter()
        .flat_map(|p| p["data"].as_array().into_iter().flatten())
        .flat_map(|b| b["results"].as_array().into_iter().flatten())
}

pub fn parse_openai_costs(pages: &[Value], users: &Directory) -> Result<Vec<Line>, String> {
    let mut out = Vec::new();
    for r in openai_results(pages) {
        only_usd(&r["amount"]["currency"])?;
        let cost = decimal(&r["amount"]["value"]).ok_or_else(|| t("team.error.format"))?;
        if cost == 0.0 {
            continue;
        }
        let (key, label, kind) = openai_actor(&r["user_id"], users);
        out.push(Line {
            key,
            label,
            kind,
            model: None,
            tokens: None,
            cost_usd: Some(cost),
        });
    }
    Ok(out)
}

pub fn parse_openai_usage(pages: &[Value], users: &Directory) -> Vec<Line> {
    openai_results(pages)
        .filter_map(|r| {
            // `input_tokens` comprend déjà le cache.
            let tokens =
                r["input_tokens"].as_i64().unwrap_or(0) + r["output_tokens"].as_i64().unwrap_or(0);
            let (key, label, kind) = openai_actor(&r["user_id"], users);
            (tokens > 0).then(|| Line {
                key,
                label,
                kind,
                model: text(&r["model"]).map(str::to_string),
                tokens: Some(tokens),
                cost_usd: None,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Le rapport de dépenses importé
// ---------------------------------------------------------------------------

/// Découpe un CSV (RFC 4180), séparé par des virgules ou des points-virgules.
fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    let header = text.lines().next().unwrap_or("");
    let sep = if header.matches(';').count() > header.matches(',').count() {
        ';'
    } else {
        ','
    };
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    rows
}

/// « User's email » et « user_email » désignent la même colonne.
fn column(name: &str) -> String {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// Lit le rapport de dépenses de Claude Team ou Enterprise.
///
/// La documentation décrit les colonnes sans donner la ligne d'en-tête : on les
/// reconnaît par leur nom, et une colonne absente ou un nombre illisible refuse
/// le fichier entier plutôt que de rendre un total amputé.
pub fn parse_report(text: &str) -> Result<Vec<Line>, String> {
    let rows = csv_rows(text);
    let Some((header, body)) = rows.split_first() else {
        return Err(t("team.error.emptyReport"));
    };
    let names: Vec<String> = header.iter().map(|h| column(h)).collect();
    let find = |test: &dyn Fn(&str) -> bool| names.iter().position(|n| test(n));
    let need = |found: Option<usize>, name: &str| {
        found.ok_or_else(|| tp("team.error.column", &[("column", name.to_string())]))
    };
    let email = need(find(&|n| n.contains("email")), "email")?;
    let spend = need(find(&|n| n == "total_net_spend_usd"), "total_net_spend_usd")?;
    let account = find(&|n| n == "account_uuid");
    let model = find(&|n| n == "model");
    let prompt = find(&|n| n == "total_prompt_tokens");
    let completion = find(&|n| n == "total_completion_tokens");

    let mut out = Vec::new();
    for (i, row) in body.iter().enumerate() {
        let cell = |c: usize| row.get(c).map_or("", |s| s.trim());
        let number = |c: usize| -> Result<f64, String> {
            match cell(c) {
                "" => Ok(0.0),
                raw => raw
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| {
                        tp(
                            "team.error.number",
                            // La ligne d'en-tête compte : c'est celle du tableur.
                            &[("line", (i + 2).to_string()), ("value", raw.to_string())],
                        )
                    }),
            }
        };
        if row.len() != header.len() {
            return Err(tp("team.error.row", &[("line", (i + 2).to_string())]));
        }
        let tokens = match (prompt, completion) {
            (Some(p), Some(c)) => Some((number(p)? + number(c)?) as i64),
            _ => None,
        };
        let cost = number(spend)?;
        if cost == 0.0 && tokens.unwrap_or(0) == 0 {
            continue;
        }
        let some = |s: &'_ str| (!s.is_empty()).then(|| s.to_string());
        let (mail, id) = (some(cell(email)), account.and_then(|a| some(cell(a))));
        let (key, label, kind) = person(mail.as_deref(), None, id.as_deref());
        out.push(Line {
            key,
            label,
            kind,
            model: model.and_then(|m| some(cell(m))),
            tokens,
            cost_usd: Some(cost),
        });
    }
    if out.is_empty() {
        return Err(t("team.error.emptyReport"));
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub imported_at: i64,
    pub lines: Vec<Line>,
}

/// Les rapports importés, par mois.
pub type Reports = BTreeMap<String, Imported>;

pub fn load_reports() -> Result<Reports, String> {
    let path = store::team_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| tp("team.error.store", &[("error", e.to_string())])),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Reports::new()),
        Err(e) => Err(tp("team.error.store", &[("error", e.to_string())])),
    }
}

fn save_reports(reports: &Reports) -> Result<(), String> {
    let json = serde_json::to_string(reports).map_err(|e| e.to_string())?;
    store::write_atomic(&store::team_path(), &json, 0o600).map_err(|e| e.to_string())
}

/// Rattache un rapport à un mois ; celui qu'il avait déjà est remplacé. Rend le
/// nombre de personnes lues.
pub fn import_report(month: &str, text: &str, now: i64) -> Result<usize, String> {
    bounds(month, now).ok_or_else(|| t("team.error.month"))?;
    let lines = parse_report(text)?;
    let people: std::collections::HashSet<&str> = lines
        .iter()
        .filter(|l| l.kind == Kind::Person)
        .map(|l| l.key.as_str())
        .collect();
    let n = people.len();
    let mut reports = load_reports()?;
    reports.insert(
        month.to_string(),
        Imported {
            imported_at: now,
            lines,
        },
    );
    save_reports(&reports)?;
    Ok(n)
}

pub fn remove_report(month: &str) -> Result<(), String> {
    let mut reports = load_reports()?;
    if reports.remove(month).is_some() {
        save_reports(&reports)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Le rapport affiché
// ---------------------------------------------------------------------------

fn add<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    }
}

fn by_cost(a: (Option<f64>, Option<i64>), b: (Option<f64>, Option<i64>)) -> std::cmp::Ordering {
    let cost = |c: Option<f64>| c.unwrap_or(0.0);
    cost(b.0)
        .total_cmp(&cost(a.0))
        .then(b.1.unwrap_or(0).cmp(&a.1.unwrap_or(0)))
}

#[derive(Default)]
struct Acc {
    label: String,
    cost: Option<f64>,
    tokens: Option<i64>,
    models: BTreeMap<String, (Option<i64>, Option<f64>)>,
}

/// Réunit les sources d'un mois. `report` est le rapport importé pour ce mois.
pub fn build(
    month: &str,
    fetched: &[SourceData],
    report: Option<&Imported>,
    config: &Config,
    now: i64,
) -> TeamReport {
    let mut sources: Vec<SourceData> = fetched.to_vec();
    // L'API d'Enterprise et son rapport de dépenses décrivent la même chose.
    let covered = sources
        .iter()
        .any(|s| s.id == ENTERPRISE && s.error.is_none());
    if let Some(r) = report {
        sources.push(SourceData {
            id: REPORT.to_string(),
            lines: r.lines.clone(),
            refreshed_at: Some(r.imported_at),
            ..SourceData::default()
        });
    }
    let ignored = |s: &SourceData| s.id == REPORT && covered;

    let mut acc: BTreeMap<(Kind, String), Acc> = BTreeMap::new();
    for line in sources
        .iter()
        .filter(|s| !ignored(s))
        .flat_map(|s| &s.lines)
    {
        let a = acc.entry((line.kind, line.key.clone())).or_default();
        if a.label.is_empty() {
            a.label.clone_from(&line.label);
        }
        a.cost = add(a.cost, line.cost_usd);
        a.tokens = add(a.tokens, line.tokens);
        if let Some(raw) = &line.model {
            let label = resolve_model(raw, Some(&config.model_overrides)).label;
            let m = a.models.entry(label.to_string()).or_default();
            m.0 = add(m.0, line.tokens);
            m.1 = add(m.1, line.cost_usd);
        }
    }

    let budget = config.team.budget_usd.filter(|b| *b > 0.0);
    let mut members: Vec<Member> = acc
        .into_iter()
        .map(|((kind, _), a)| {
            let mut models: Vec<ModelShare> = a
                .models
                .into_iter()
                .map(|(label, (tokens, cost_usd))| ModelShare {
                    label,
                    tokens,
                    cost_usd,
                })
                .collect();
            models.sort_by(|x, y| by_cost((x.cost_usd, x.tokens), (y.cost_usd, y.tokens)));
            Member {
                rank: 0,
                label: (config.team.show_names && !a.label.is_empty()).then_some(a.label),
                kind,
                cost_usd: a.cost,
                tokens: a.tokens,
                models,
                over_budget: kind == Kind::Person
                    && budget.is_some_and(|b| a.cost.is_some_and(|c| c > b)),
            }
        })
        .collect();
    members.sort_by(|x, y| {
        x.kind
            .cmp(&y.kind)
            .then(by_cost((x.cost_usd, x.tokens), (y.cost_usd, y.tokens)))
    });
    let mut rank: HashMap<Kind, usize> = HashMap::new();
    for m in &mut members {
        let r = rank.entry(m.kind).or_default();
        *r += 1;
        m.rank = *r;
    }

    let people: Vec<&Member> = members.iter().filter(|m| m.kind == Kind::Person).collect();
    let people_cost = people.iter().fold(None, |s, m| add(s, m.cost_usd));
    TeamReport {
        month: month.to_string(),
        months: months(now),
        partial: months(now).first().is_some_and(|m| m == month),
        names_shown: config.team.show_names,
        budget_usd: budget,
        cost_usd: members.iter().fold(None, |s, m| add(s, m.cost_usd)),
        tokens: members.iter().fold(None, |s, m| add(s, m.tokens)),
        people: people.len(),
        per_person_usd: people_cost.map(|c: f64| c / people.len() as f64),
        over_budget: people.iter().filter(|m| m.over_budget).count(),
        sources: sources
            .iter()
            .map(|s| SourceState {
                id: s.id.clone(),
                error: s.error.clone(),
                warning: s.warning.clone(),
                refreshed_at: s.refreshed_at,
                ignored: ignored(s),
                cost_usd: s.lines.iter().fold(None, |acc, l| add(acc, l.cost_usd)),
            })
            .collect(),
        members,
    }
}

/// Le nom à écrire, ou ce qui le remplace quand il est masqué.
fn display_name(m: &Member) -> String {
    let n = |key: &str| tp(key, &[("n", m.rank.to_string())]);
    match (&m.label, m.kind) {
        (Some(l), _) => l.clone(),
        (None, Kind::Person) => n("team.person"),
        (None, Kind::Service) => n("team.service"),
        (None, Kind::Unattributed) => t("team.unattributed"),
    }
}

/// Les lignes du CSV, avec les mêmes noms — ou la même absence — qu'à l'écran.
pub fn export_rows(report: &TeamReport) -> Vec<Vec<String>> {
    // Un nom est choisi par la personne : ouvert dans un tableur, « =… » y
    // deviendrait une formule.
    let inert = |s: String| {
        if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            format!("'{s}")
        } else {
            s
        }
    };
    let mut rows = vec![["month", "who", "kind", "cost_usd", "tokens", "models"]
        .map(str::to_string)
        .to_vec()];
    rows.extend(report.members.iter().map(|m| {
        vec![
            report.month.clone(),
            inert(display_name(m)),
            match m.kind {
                Kind::Person => "person",
                Kind::Service => "service",
                Kind::Unattributed => "unattributed",
            }
            .to_string(),
            m.cost_usd.map_or_else(String::new, |c| format!("{c:.4}")),
            m.tokens.map_or_else(String::new, |n| n.to_string()),
            inert(
                m.models
                    .iter()
                    .map(|x| x.label.as_str())
                    .collect::<Vec<_>>()
                    .join(" + "),
            ),
        ]
    }));
    rows
}
