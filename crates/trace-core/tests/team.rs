//! La vue Équipe : l'analyse des réponses et la réunion des sources, sans
//! réseau. Les fautes qui guettent ici : compter deux fois une dépense, en
//! perdre une sans le dire, et laisser passer un nom qui devait être masqué.

use serde_json::json;
use trace_core::store::Config;
use trace_core::team::{
    bounds, build, export_rows, import_report, load_reports, months, parse_anthropic,
    parse_openai_costs, parse_openai_usage, parse_openai_users, parse_report, remove_report,
    Imported, Kind, SourceData, ENTERPRISE, REPORT,
};

/// Le 19 décembre 2026 à midi, en temps universel.
const NOW: i64 = 1_797_681_600_000;

fn config(show_names: bool, budget: Option<f64>) -> Config {
    let mut c = Config::default();
    c.team.enabled = true;
    c.team.show_names = show_names;
    c.team.budget_usd = budget;
    c
}

fn source(id: &str, lines: Vec<trace_core::team::Line>) -> SourceData {
    SourceData {
        id: id.into(),
        lines,
        ..SourceData::default()
    }
}

fn near(a: Option<f64>, b: f64) {
    let a = a.expect("un montant");
    assert!((a - b).abs() < 1e-9, "{a} ≠ {b}");
}

fn cost_page() -> serde_json::Value {
    json!({
        "data_refreshed_at": "2026-12-18T16:00:00Z",
        "has_more": false,
        "next_page": null,
        "data": [
            { "group": { "actor": { "type": "user_actor", "user_id": "user_1", "email_address": "Ada@example.com", "name": "Ada" }, "model": "claude-opus-5" },
              "cost": { "currency": "USD", "amount": "41280.000000", "list_amount": "51600.000000" } },
            { "group": { "actor": { "type": "user_actor", "user_id": "user_2", "email_address": null, "name": "Deleted User", "deleted": true }, "model": null },
              "cost": { "currency": "USD", "amount": "100.500000" } },
            { "group": { "actor": { "type": "service_account_actor", "service_account_id": "svac_1" }, "model": "claude-opus-5" },
              "cost": { "currency": "USD", "amount": "2000" } },
            { "group": { "actor": null, "model": "claude-opus-5" },
              "cost": { "currency": "USD", "amount": "300" } }
        ]
    })
}

#[test]
fn les_montants_anthropic_sont_des_centimes() {
    let (lines, at) = parse_anthropic(&[cost_page()]).unwrap();
    assert_eq!(lines.len(), 4);
    assert!(at.is_some());
    near(lines[0].cost_usd, 412.8);
    assert_eq!(lines[0].key, "ada@example.com");
    // Un compte supprimé garde son identifiant : sa dépense reste à lui.
    assert_eq!(lines[1].key, "user_2");
    assert_eq!(lines[2].kind, Kind::Service);
    assert_eq!(lines[3].kind, Kind::Unattributed);
}

#[test]
fn un_montant_illisible_ou_une_autre_devise_refuse_la_reponse() {
    for cost in [
        json!({ "currency": "USD", "amount": "n/a" }),
        json!({ "currency": "EUR", "amount": "100" }),
    ] {
        let page = json!({ "data": [{ "group": { "actor": null }, "cost": cost }] });
        assert!(parse_anthropic(&[page]).is_err());
    }
}

#[test]
fn une_personne_est_la_meme_chez_deux_fournisseurs() {
    let (mut claude, _) = parse_anthropic(&[cost_page()]).unwrap();
    let usage = json!({ "data": [
        { "group": { "actor": { "type": "user_actor", "user_id": "user_1", "email_address": "ada@example.com" }, "model": "claude-opus-5" },
          "usage": { "total_tokens": 1000 } }
    ] });
    claude.extend(parse_anthropic(&[usage]).unwrap().0);

    let users = parse_openai_users(&[json!({ "data": [
        { "id": "user-a", "email": "ada@example.com", "name": "Ada", "is_service_account": false },
        { "id": "user-s", "email": null, "name": "robot", "is_service_account": true }
    ] })]);
    let costs = json!({ "data": [{ "results": [
        { "user_id": "user-a", "amount": { "value": 10.0, "currency": "usd" } },
        { "user_id": "user-s", "amount": { "value": 1.0, "currency": "usd" } },
        { "user_id": "user-x", "amount": { "value": 2.0, "currency": "usd" } }
    ] }] });
    let tokens = json!({ "data": [{ "results": [
        // Le cache est déjà dans `input_tokens`.
        { "user_id": "user-a", "model": "gpt-5", "input_tokens": 500, "input_cached_tokens": 400, "output_tokens": 50 }
    ] }] });
    let mut openai = parse_openai_costs(&[costs], &users).unwrap();
    openai.extend(parse_openai_usage(&[tokens], &users));

    let r = build(
        "2026-12",
        &[source(ENTERPRISE, claude), source("openai-api", openai)],
        None,
        &config(true, Some(400.0)),
        NOW,
    );
    let ada = &r.members[0];
    assert_eq!(ada.label.as_deref(), Some("Ada@example.com"));
    near(ada.cost_usd, 422.8);
    assert_eq!(ada.tokens, Some(1550));
    assert_eq!(ada.models.len(), 2);
    assert!(ada.over_budget);
    // Ada, le compte supprimé, et l'identifiant absent de l'annuaire.
    assert_eq!((r.people, r.over_budget), (3, 1));
    // Rien ne se perd : services et non-attribué sont dans le total, pas dans
    // la moyenne par personne.
    near(r.cost_usd, 422.8 + 1.005 + 2.0 + 20.0 + 1.0 + 3.0);
    near(r.per_person_usd, (422.8 + 1.005 + 2.0) / 3.0);
    assert!(r.partial);
}

#[test]
fn des_tokens_inconnus_ne_valent_pas_zero() {
    let (lines, _) = parse_anthropic(&[cost_page()]).unwrap();
    let r = build(
        "2026-11",
        &[source(ENTERPRISE, lines)],
        None,
        &config(true, None),
        NOW,
    );
    assert_eq!(r.tokens, None);
    assert!(r.members.iter().all(|m| m.tokens.is_none()));
    assert!(!r.partial);
}

#[test]
fn masques_les_noms_ne_sortent_pas_du_coeur() {
    let (lines, _) = parse_anthropic(&[cost_page()]).unwrap();
    let r = build(
        "2026-12",
        &[source(ENTERPRISE, lines)],
        None,
        &config(false, None),
        NOW,
    );
    let sent = serde_json::to_string(&r).unwrap() + &format!("{:?}", export_rows(&r));
    for secret in ["example.com", "user_", "svac_", "Deleted"] {
        assert!(
            !sent.to_lowercase().contains(&secret.to_lowercase()),
            "{secret} a fui"
        );
    }
    assert_eq!(r.members[1].rank, 2);
}

const CSV: &str = "\u{feff}User's email,Account UUID,Product,Model,total_requests,total_prompt_tokens,total_completion_tokens,total_net_spend_usd,total_gross_spend_usd\r\n\
ada@example.com,u1,\"Chat, web\",claude-opus-5,3,1000,200,12.50,15\r\n\
ada@example.com,u1,Claude Code,claude-opus-5,3,10,20,0.5,1\r\n\
=cmd@example.com,u2,Chat,claude-opus-5,1,5,5,1.25,2\r\n";

#[test]
fn le_rapport_de_depenses_se_lit_avec_ses_colonnes_decrites() {
    let lines = parse_report(CSV).unwrap();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].tokens, Some(1200));
    near(lines[0].cost_usd, 12.5);

    // Un nom choisi par quelqu'un ne devient pas une formule de tableur.
    let imported = Imported {
        imported_at: NOW,
        lines,
    };
    let r = build("2026-12", &[], Some(&imported), &config(true, None), NOW);
    near(r.cost_usd, 14.25);
    assert_eq!(export_rows(&r)[2][1], "'=cmd@example.com");
}

#[test]
fn un_rapport_douteux_est_refuse_en_entier() {
    for bad in [
        "",
        "email,model\na@example.com,x\n",
        "email,total_net_spend_usd\n",
        "email,total_net_spend_usd\na@example.com,12,50\n",
        "email,total_net_spend_usd\na@example.com,\"12,50\"\n",
    ] {
        assert!(parse_report(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn l_api_enterprise_et_son_rapport_ne_s_ajoutent_pas() {
    let (lines, _) = parse_anthropic(&[cost_page()]).unwrap();
    let report = Imported {
        imported_at: NOW,
        lines: parse_report(CSV).unwrap(),
    };
    let api = source(ENTERPRISE, lines);
    let r = build(
        "2026-12",
        std::slice::from_ref(&api),
        Some(&report),
        &config(true, None),
        NOW,
    );
    near(r.cost_usd, 412.8 + 1.005 + 20.0 + 3.0);
    assert!(r.sources.iter().any(|s| s.id == REPORT && s.ignored));

    // L'API en panne, le rapport reprend sa place.
    let down = SourceData {
        error: Some("503".into()),
        lines: Vec::new(),
        ..api
    };
    let r = build("2026-12", &[down], Some(&report), &config(true, None), NOW);
    near(r.cost_usd, 14.25);
}

#[test]
fn les_mois_vont_du_plus_recent_a_un_an_en_arriere() {
    let m = months(NOW);
    assert_eq!(
        (m.len(), m[0].as_str(), m[11].as_str()),
        (12, "2026-12", "2026-01")
    );
    let (from, to) = bounds("2026-11", NOW).unwrap();
    assert_eq!((to - from).num_days(), 30);
    assert_eq!(bounds("2026-12", NOW).unwrap().1.timestamp_millis(), NOW);
    for bad in ["2027-01", "2026-13", "2026-1", "", "../../x"] {
        assert!(bounds(bad, NOW).is_none(), "{bad}");
    }
}

#[test]
fn un_rapport_importe_se_garde_se_remplace_et_se_retire() {
    let dir = std::env::temp_dir().join(format!("trace-team-{}", std::process::id()));
    std::env::set_var("TRACE_HOME", &dir);
    assert_eq!(import_report("2026-11", CSV, NOW), Ok(2));
    assert_eq!(import_report("2026-11", CSV, NOW), Ok(2));
    assert_eq!(load_reports().unwrap()["2026-11"].lines.len(), 3);
    assert!(import_report("2027-11", CSV, NOW).is_err());

    // Un fichier abîmé se signale ; il n'est pas écrasé par un import.
    let path = trace_core::store::team_path();
    let good = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, "{").unwrap();
    assert!(import_report("2026-11", CSV, NOW).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");

    std::fs::write(&path, good).unwrap();
    remove_report("2026-11").unwrap();
    assert!(load_reports().unwrap().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}
