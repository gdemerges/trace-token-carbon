//! La surface IPC : tout ce que l'interface peut demander, et rien d'autre.
//!
//! Une commande n'existe pour le renderer que si elle est enregistrée dans
//! `lib.rs` et exposée par `bridge.js`. Les calculs vivent dans `trace_core` ;
//! ce module ne fait que traduire les arguments et les retours.
//!
//! Une commande qui échoue le dit à l'interface, plutôt que de rendre une
//! valeur plausible.

use crate::state::AppState;
use crate::windows;
use serde_json::{json, Value};
use tauri::{AppHandle, State};
use trace_core::core::SnapshotOptions;
use trace_core::i18n;

/// Traduit les options venues de l'interface.
///
/// Le renderer envoie `days: 'all'` pour « aussi loin que possible » : une
/// chaîne là où les autres valeurs sont des nombres. On la reconnaît ici
/// plutôt que de laisser la désérialisation échouer en silence et retomber sur
/// trente jours sans rien dire.
fn snapshot_options(options: Option<Value>) -> SnapshotOptions {
    let Some(o) = options else {
        return SnapshotOptions::default();
    };
    let days = &o["days"];
    if days.as_str() == Some("all") {
        return SnapshotOptions {
            all: true,
            ..SnapshotOptions::default()
        };
    }
    SnapshotOptions {
        days: days.as_i64(),
        all: false,
        to: o["to"].as_i64(),
    }
}

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

// `async` sur tout ce qui lit des fichiers, le trousseau ou le réseau : une
// commande ordinaire s'exécute sur le fil de l'interface, et un réseau qui
// traîne y figeait les fenêtres jusqu'à l'expiration du délai.

#[tauri::command(async)]
pub fn snapshot(state: State<'_, AppState>, options: Option<Value>) -> Value {
    let mut v = to_value(&state.snapshot(&snapshot_options(options)));
    if let Some(o) = v.as_object_mut() {
        o.insert("update".into(), to_value(&state.update()));
    }
    v
}

/// Le bouton ⟳ : relit tout, et rend l'instantané de la période affichée.
#[tauri::command(async)]
pub fn refresh(state: State<'_, AppState>, options: Option<Value>) -> Value {
    state.refresh(true);
    snapshot(state, options)
}

#[tauri::command(async)]
pub fn config_get(state: State<'_, AppState>) -> Value {
    // Jamais de clé vers l'interface — elles ne sont d'ailleurs pas
    // sérialisées. Elle n'a besoin que de savoir qu'il y en a une, et si le
    // trousseau répond.
    let c = state.config();
    let mut v = to_value(&c);
    if let Some(o) = v.as_object_mut() {
        o.insert(
            "hasKeys".into(),
            json!({
                "anthropic": c.anthropic_admin_key.is_some(),
                "openai": c.openai_admin_key.is_some(),
                "analytics": c.claude_analytics_key.is_some(),
            }),
        );
        o.insert(
            "encryptionAvailable".into(),
            json!(trace_core::secrets::available()),
        );
    }
    v
}

#[tauri::command(async)]
pub fn config_set(app: AppHandle, state: State<'_, AppState>, mut patch: Value) -> Value {
    // Le raccourci d'abord : s'il est refusé, on ne l'enregistre pas — le
    // reste du correctif, lui, s'applique. Enregistrer une chaîne qu'on sait
    // inopérante ferait mentir les réglages au prochain démarrage.
    let old_shortcut = state.config().shortcut;
    let mut shortcut_ok = true;
    let requested = patch["shortcut"].as_str().map(|s| s.trim().to_string());
    let requested = requested.filter(|n| *n != old_shortcut);
    if let Some(new) = &requested {
        shortcut_ok = crate::replace_shortcut(&app, &old_shortcut, new);
        state.set_shortcut_registered(shortcut_ok || state.shortcut_registered());
        if !shortcut_ok {
            if let Some(p) = patch.as_object_mut() {
                p.remove("shortcut");
            }
        }
    }

    let old_locale = state.config().locale;
    match state.patch_config(patch) {
        Ok(c) => {
            if c.locale != old_locale {
                crate::rebuild_tray_menu(&app);
            }
            if c.locale != old_locale || c.shortcut != old_shortcut {
                windows::reload_popover(&app);
            }
            crate::apply_launch_at_login(&app, c.launch_at_login);
            let mut v = to_value(&c);
            // Absent quand rien n'a changé : l'interface ne teste que `false`.
            if !shortcut_ok {
                if let Some(o) = v.as_object_mut() {
                    o.insert("shortcutOk".into(), json!(false));
                }
            }
            v
        }
        Err(e) => {
            log::error!("config_set : {e}");
            // Rien n'a été enregistré : le nouveau raccourci ne doit pas rester
            // actif sous des réglages qui montrent l'ancien.
            if let Some(new) = requested.filter(|_| shortcut_ok) {
                crate::replace_shortcut(&app, &new, &old_shortcut);
            }
            json!({ "error": e })
        }
    }
}

/// Le catalogue de traductions, servi tel quel. C'est du JSON des deux côtés :
/// rien à porter, seulement à livrer.
#[tauri::command]
pub fn strings(state: State<'_, AppState>) -> Value {
    let locale = i18n::resolve_locale(Some(&state.config().locale), sys_locale().as_deref());
    i18n::set_locale(locale);
    // `locale` et `intlLocale` sont les noms que lit `initI18n` : n'envoyer
    // que `lang` laissait l'interface anglaise formater nombres et dates à la
    // française (« 1 234,5 »).
    let intl_locale = match locale {
        "en" => "en-US",
        _ => "fr-FR",
    };
    json!({
        "locale": locale,
        "intlLocale": intl_locale,
        "strings": i18n::catalog_json(locale),
    })
}

/// Langue du système.
///
/// Surtout pas `LANG` : le terminal la fixe, et elle vaut couramment
/// « en_US.UTF-8 » sur un poste réglé en français — l'application lancée
/// depuis un terminal s'affichait alors en anglais. On demande au système.
fn sys_locale() -> Option<String> {
    sys_locale::get_locale()
}

/// Enregistre une clé Admin dans le trousseau du système.
///
/// `null` ou une chaîne vide EFFACE la clé plutôt que d'en stocker une vide :
/// c'est le geste par lequel l'utilisateur retire son accès, et une chaîne
/// vide passée à l'API produirait un 401 incompréhensible.
///
/// Rend `{ ok, error }`, la forme qu'attend l'écran de réglages : un simple
/// booléen n'y affichait qu'un « undefined » en cas d'échec.
#[tauri::command(async)]
pub fn key_set(state: State<'_, AppState>, provider: String, value: Option<String>) -> Value {
    // Avant le trousseau, qui n'y est pour rien.
    if value
        .as_deref()
        .is_some_and(|v| !trace_core::secrets::well_formed(v))
    {
        return json!({ "ok": false, "error": i18n::t("set.keyMalformed") });
    }
    match state.set_key(&provider, value.as_deref()) {
        Ok(()) => {
            // La clé change ce que les sources peuvent lire : on relit tout de
            // suite plutôt que d'attendre le prochain cycle.
            state.refresh(true);
            json!({ "ok": true })
        }
        Err(e) => {
            log::error!("key_set : {e}");
            json!({ "ok": false, "error": i18n::t1("set.keychainError", "error", e) })
        }
    }
}

#[tauri::command(async)]
pub fn calibrate(state: State<'_, AppState>, gauge_id: String, percent: f64) -> Value {
    match state.calibrate(&gauge_id, percent) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[tauri::command(async)]
pub fn dashboard_open(app: AppHandle) {
    if let Some(win) = windows::popover(&app) {
        let _ = win.hide();
    }
    if let Err(e) = windows::show_dashboard(&app) {
        log::error!("ouverture du tableau de bord : {e}");
    }
}

#[tauri::command]
pub fn popover_close(app: AppHandle) {
    if let Some(win) = windows::popover(&app) {
        let _ = win.hide();
    }
}

/// Ajuste la hauteur du popover à son contenu.
#[tauri::command]
pub fn popover_resize(app: AppHandle, height: f64) {
    if let Some(win) = windows::popover(&app) {
        windows::resize_popover(&win, height);
    }
}

/// Écrit un export dans le dossier Téléchargements et rend son chemin.
///
/// Sans boîte de dialogue : un export doit atterrir quelque part de prévisible
/// et se dire dans un message. L'heure est dans le nom, pour qu'un second
/// export du jour n'écrase pas le premier.
fn save_export(
    stem: &str,
    suffix: &str,
    ext: &str,
    content: &str,
) -> Result<std::path::PathBuf, String> {
    let dir =
        dirs::download_dir().unwrap_or_else(|| trace_core::util::home_dir().join("Downloads"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stamp = chrono::Local::now().format("%Y-%m-%d-%H%M%S");
    let mut n = 1;
    loop {
        // Deux exports dans la même seconde : le second prend un numéro.
        let again = if n > 1 {
            format!("-{n}")
        } else {
            String::new()
        };
        let path = dir.join(format!("{stem}-{stamp}{again}{suffix}.{ext}"));
        match trace_core::util::write_private(&path, content) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
}

fn export_result(res: Result<Value, String>) -> Value {
    res.unwrap_or_else(|e| {
        log::error!("export : {e}");
        json!({ "ok": false, "error": e })
    })
}

/// Exporte les données en CSV, plus l'annexe méthodologique à côté.
///
/// Un tableau de grammes sans les facteurs qui l'ont produit n'est pas
/// vérifiable : les deux fichiers partent ensemble. Rend la forme qu'attend
/// l'interface — `{ ok, rows, filePath }` — et non le texte brut : rendre le
/// CSV sans l'écrire laissait le bouton d'export muet.
#[tauri::command(async)]
pub fn export_csv(state: State<'_, AppState>, options: Option<Value>) -> Value {
    export_result((|| {
        let (data, method) = state.export_csv(&snapshot_options(options));
        let path = save_export("trace-export", "", "csv", &data)?;
        save_export("trace-export", "-methodology", "csv", &method)?;
        Ok(json!({
            "ok": true,
            // Sans l'en-tête.
            "rows": data.lines().count().saturating_sub(1),
            "filePath": path.to_string_lossy(),
        }))
    })())
}

/// Exporte le rapport carbone en Markdown.
#[tauri::command(async)]
pub fn export_report(state: State<'_, AppState>, options: Option<Value>) -> Value {
    export_result((|| {
        let md = state.report_markdown(&snapshot_options(options));
        let path = save_export("trace-carbon-report", "", "md", &md)?;
        Ok(json!({ "ok": true, "filePath": path.to_string_lossy() }))
    })())
}

/// Écrit l'historique de ce poste dans Téléchargements, à porter sur un autre.
#[tauri::command(async)]
pub fn history_export(state: State<'_, AppState>) -> Value {
    export_result((|| {
        let path = save_export("trace-history", "", "json", &state.export_history()?)?;
        Ok(json!({ "ok": true, "filePath": path.to_string_lossy() }))
    })())
}

/// Importe l'historique d'un autre poste. L'interface en envoie le CONTENU,
/// choisi dans le sélecteur du système : elle ne désigne jamais un chemin.
#[tauri::command(async)]
pub fn history_import(app: AppHandle, state: State<'_, AppState>, content: String) -> Value {
    match state.import_history(&content) {
        Ok(done) => {
            crate::signal_update(&app);
            json!({ "ok": true, "imported": done })
        }
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[tauri::command(async)]
pub fn machine_remove(app: AppHandle, state: State<'_, AppState>, id: String) -> Value {
    match state.remove_machine(&id) {
        Ok(()) => {
            crate::signal_update(&app);
            json!({ "ok": true })
        }
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// La vue Équipe, pour un mois (`AAAA-MM`). Rend `{ ok, report }` ou `{ ok, error }`.
#[tauri::command(async)]
pub fn team_get(state: State<'_, AppState>, month: Option<String>, force: bool) -> Value {
    match state.team(month.as_deref(), force) {
        Ok(r) => json!({ "ok": true, "report": r }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// Rattache un rapport de dépenses à un mois. Comme pour un poste importé,
/// l'interface en envoie le contenu et ne désigne jamais un chemin.
#[tauri::command(async)]
pub fn team_import(state: State<'_, AppState>, month: String, content: String) -> Value {
    match state.team_import(&month, &content) {
        Ok(people) => json!({ "ok": true, "people": people }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[tauri::command(async)]
pub fn team_report_remove(state: State<'_, AppState>, month: String) -> Value {
    match state.team_remove_report(&month) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// Le mois affiché, en CSV. Les noms y sont masqués s'ils le sont à l'écran.
#[tauri::command(async)]
pub fn team_export(state: State<'_, AppState>, month: String) -> Value {
    export_result((|| {
        let rows = trace_core::team::export_rows(&state.team(Some(&month), false)?);
        let path = save_export(
            &format!("trace-team-{month}"),
            "",
            "csv",
            &trace_core::aggregate::to_csv(&rows),
        )?;
        Ok(json!({ "ok": true, "rows": rows.len() - 1, "filePath": path.to_string_lossy() }))
    })())
}

#[tauri::command]
pub fn shortcut_status(state: State<'_, AppState>) -> Value {
    json!({
        "registered": state.shortcut_registered(),
        "accelerator": state.config().shortcut,
    })
}

#[tauri::command]
pub fn open_external(app: AppHandle, url: String) {
    // HTTPS vers une liste fermée d'hôtes : le dépôt et les éditeurs des
    // sources citées. Voir `trace_core::util::external_url_allowed`.
    if !trace_core::util::external_url_allowed(&url) {
        log::warn!("ouverture refusée, adresse hors liste : {url}");
        return;
    }
    use tauri_plugin_opener::OpenerExt;
    if let Err(e) = app.opener().open_url(url, None::<&str>) {
        log::error!("ouverture externe : {e}");
    }
}

/// Remonte une erreur du renderer au journal du processus principal.
///
/// Sans cela, une exception dans une vue reste invisible : elle vide un écran
/// et personne ne sait pourquoi.
#[tauri::command]
pub fn renderer_log(kind: String, message: String, source: String, line: u32) {
    let origin = if source.is_empty() {
        String::new()
    } else {
        format!(" [{source}:{line}]")
    };
    log::error!("renderer/{kind}{origin} : {message}");
}

#[tauri::command]
pub fn quit(app: AppHandle) {
    trace_core::store::release_ownership();
    app.exit(0);
}
