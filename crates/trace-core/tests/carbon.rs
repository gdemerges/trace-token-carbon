//! Empreinte carbone — portage des intentions qui gardaient déjà la version
//! Electron, plus les invariants que le portage lui-même met en jeu.

use trace_core::carbon::{self, factors, Options, Pair};
use trace_core::models::{param_profile, resolve_model, Confidence, Model, ParamProfile, Range};
use trace_core::util::Tokens;

fn tk(input: i64, output: i64, cache_read: i64, cache_write: i64) -> Tokens {
    Tokens {
        input,
        output,
        cache_read,
        cache_write,
        ..Tokens::empty()
    }
}

fn opus() -> Model {
    resolve_model("claude-opus-5", None)
}

fn est(t: Tokens, m: &Model) -> carbon::Estimate {
    carbon::estimate(&t, m, &Options::default())
}

#[test]
fn la_fourchette_est_ordonnee_et_le_median_est_dedans() {
    let e = est(tk(5000, 800, 0, 0), &opus());
    assert!(e.grams_co2e.min < e.grams_co2e.max);
    assert!(e.grams_co2e.mid >= e.grams_co2e.min && e.grams_co2e.mid <= e.grams_co2e.max);
}

#[test]
fn aucun_token_consomme_aucune_empreinte() {
    let e = est(tk(0, 0, 0, 0), &opus());
    assert_eq!(e.grams_co2e.max, 0.0);
    assert_eq!(e.energy_wh.max, 0.0);
}

#[test]
fn croissance_monotone_avec_le_volume() {
    let m = resolve_model("claude-sonnet-5", None);
    let a = est(tk(0, 1000, 0, 0), &m).grams_co2e.mid;
    let b = est(tk(0, 2000, 0, 0), &m).grams_co2e.mid;
    assert!(
        b > a * 1.9 && b < a * 2.1,
        "doit être quasi linéaire dans le volume"
    );
}

#[test]
fn un_token_genere_coute_bien_plus_qu_un_token_lu_en_cache() {
    let m = opus();
    let out = est(tk(0, 10_000, 0, 0), &m).grams_co2e.mid;
    let cached = est(tk(0, 0, 10_000, 0), &m).grams_co2e.mid;
    assert!(
        out > cached * 50.0,
        "sortie {out} devrait dominer le cache lu {cached}"
    );
}

/// Un modèle de taille connue, sans fourchette, pour les contrôles chiffrés.
fn sized(provider: &str, total: f64, active: f64) -> Model {
    Model {
        id: "test".into(),
        label: "test".into(),
        provider: provider.into(),
        family: "test".into(),
        former: Vec::new(),
        pricing: None,
        context: None,
        params: ParamProfile {
            total: Range::new(total, total),
            active: Range::new(active, active),
            ..param_profile("claude-opus")
        },
    }
}

fn at_batch(b: f64) -> Options {
    Options {
        pue: Some(1.0),
        batch: Some(Range::new(b, b)),
        ..Options::default()
    }
}

#[test]
fn le_decodage_rend_les_chiffres_du_paquet_ecologits() {
    // Valeurs produites par `compute_llm_impacts` du paquet Python
    // ecologits 0.12.0 : 1000 tokens générés, PUE 1, 369 gCO2e/kWh. Elles
    // trahiraient aussi bien un `gpu_count` oublié (la régression 0.12 rend
    // l'énergie d'UN GPU) qu'un lot oublié dans la part serveur.
    for (active, total, wh, usage_g, embodied_g) in [
        (70.0, 140.0, 1.0958816547, 0.4043803306, 0.1131939066),
        (20.0, 100.0, 0.3457105487, 0.1275671925, 0.0345100780),
        (70.0, 300.0, 2.1917633094, 0.8087606612, 0.2263878131),
    ] {
        let m = sized("anthropic", total, active);
        let opts = Options {
            grid_intensity: Some(369.0),
            ..at_batch(64.0)
        };
        let e = carbon::estimate(&tk(0, 1000, 0, 0), &m, &opts);
        let close = |a: f64, b: f64| (a / b - 1.0).abs() < 1e-6;
        assert!(close(e.energy_wh.mid, wh), "{} Wh", e.energy_wh.mid);
        assert!(close(e.usage_g, usage_g), "{} g d'usage", e.usage_g);
        assert!(close(e.embodied_g, embodied_g), "{} g", e.embodied_g);
    }
}

#[test]
fn au_dela_d_un_serveur_les_gpu_s_arrondissent_a_des_serveurs_entiers() {
    let gpus = |total| {
        let m = sized("anthropic", total, 50.0);
        carbon::estimate(&tk(0, 1, 0, 0), &m, &at_batch(64.0)).gpu_count
    };
    assert_eq!(gpus(10.0), 1.0);
    assert_eq!(gpus(140.0), 8.0); // 5 GPU, arrondis à la puissance de deux
    assert_eq!(gpus(800.0), 24.0); // 24 GPU : trois serveurs, et non 32
}

#[test]
fn un_lot_plus_grand_allege_la_generation_mais_pas_l_entree() {
    let m = sized("anthropic", 300.0, 70.0);
    let wh = |t: Tokens, b: f64| carbon::estimate(&t, &m, &at_batch(b)).energy_wh.mid;
    assert!(wh(tk(0, 1000, 0, 0), 128.0) < wh(tk(0, 1000, 0, 0), 32.0));
    // Le prefill occupe déjà le GPU à plein : son coût est absolu.
    assert_eq!(
        wh(tk(1000, 0, 5000, 100), 128.0),
        wh(tk(1000, 0, 5000, 100), 32.0)
    );
}

#[test]
fn un_modele_local_ne_beneficie_pas_des_lots() {
    let m = sized("local", 8.0, 8.0);
    let t = tk(0, 1000, 0, 0);
    let a = carbon::estimate(&t, &m, &at_batch(32.0)).energy_wh.mid;
    let b = carbon::estimate(&t, &m, &at_batch(128.0)).energy_wh.mid;
    assert_eq!(a, b);
    // EcoLogits 0.8 : 8,91e-5 × 8 + 1,43e-3 Wh de GPU par token, plus un
    // huitième de serveur à 1 kW pendant 8,02e-4 × 8 + 2,23e-2 s.
    let expected = 1000.0 * (2.1428e-3 + 0.028716 / 3600.0 * 125.0);
    assert!((a / expected - 1.0).abs() < 1e-6, "{a} Wh");
}

#[test]
fn le_mix_electrique_change_le_resultat_dans_le_bon_sens() {
    let m = opus();
    let fr = carbon::estimate(
        &tk(0, 5000, 0, 0),
        &m,
        &Options {
            grid_key: Some("france".into()),
            ..Options::default()
        },
    );
    let world = carbon::estimate(
        &tk(0, 5000, 0, 0),
        &m,
        &Options {
            grid_key: Some("world".into()),
            ..Options::default()
        },
    );
    assert!(world.grams_co2e.mid > fr.grams_co2e.mid);
    assert_eq!(fr.grid_intensity, 51.9);
}

#[test]
fn les_sommes_s_additionnent_borne_a_borne() {
    let m = opus();
    let a = est(tk(0, 1000, 0, 0), &m);
    let b = est(tk(0, 2000, 0, 0), &m);
    let s = carbon::sum(&[a.clone(), b.clone()]);
    assert!((s.grams_co2e.min - (a.grams_co2e.min + b.grams_co2e.min)).abs() < 1e-9);
    assert!((s.water_l.min - (a.water_l.min + b.water_l.min)).abs() < 1e-9);
}

#[test]
fn le_pue_du_fournisseur_remplace_la_moyenne_generique() {
    let anthropic = est(tk(0, 5000, 0, 0), &opus());
    assert_eq!(anthropic.infra.key, "anthropic");
    // Un PUE forcé est un choix explicite : il resserre la borne haute au lieu
    // de se faire moyenner dans la fourchette du fournisseur.
    let forced = carbon::estimate(
        &tk(0, 5000, 0, 0),
        &opus(),
        &Options {
            pue: Some(1.09),
            ..Options::default()
        },
    );
    assert!(forced.energy_wh.max < anthropic.energy_wh.max);
}

#[test]
fn l_eau_suit_l_energie_et_reste_une_fourchette() {
    let m = opus();
    let a = est(tk(0, 1000, 0, 0), &m);
    let b = est(tk(0, 2000, 0, 0), &m);
    assert!(
        a.water_l.min > 0.0 && a.water_l.min <= a.water_l.mid && a.water_l.mid <= a.water_l.max
    );
    assert!(
        (b.water_l.mid / a.water_l.mid - 2.0).abs() < 0.01,
        "linéaire en volume"
    );
}

#[test]
fn l_eau_suit_le_mix_choisi_et_rend_les_chiffres_d_ecologits() {
    let m = sized("openai", 140.0, 70.0);
    let on = |key: &str| {
        let o = Options {
            grid_key: Some(key.into()),
            ..at_batch(64.0)
        };
        carbon::estimate(&tk(0, 1000, 0, 0), &m, &o)
    };
    // WCF = énergie informatique × (WUE sur site + PUE × WUE hors site).
    let expected = 1.0958816547e-3 * (0.569 + 3.1321);
    let us = on("us-average");
    assert!((us.water_l.mid / expected - 1.0).abs() < 1e-6);
    // L'eau ne suit pas le carbone : la Suède émet moins et évapore plus.
    let se = on("sweden");
    assert!(se.grams_co2e.mid < us.grams_co2e.mid);
    assert!(se.water_l.mid > us.water_l.mid);
}

#[test]
fn un_fournisseur_inconnu_ouvre_la_fourchette_au_lieu_de_la_flatter() {
    // Le défaut ne doit jamais être l'hypothèse avantageuse : un modèle non
    // rattaché prend le mix mondial et la plage de PUE la plus large.
    let unknown = est(
        tk(0, 5000, 0, 0),
        &resolve_model("un-modele-jamais-vu", None),
    );
    assert_eq!(unknown.grid_key, "world");
    assert_eq!(unknown.confidence, Confidence::Unknown);
    let anthropic = est(tk(0, 5000, 0, 0), &opus());
    let width = |e: &carbon::Estimate| e.grams_co2e.max / e.grams_co2e.min;
    assert!(width(&unknown) > width(&anthropic));
}

#[test]
fn la_sensibilite_au_mix_est_ordonnee_et_rapportee_a_la_reference() {
    let m = opus();
    let pairs = vec![Pair {
        tokens: tk(5000, 20_000, 0, 0),
        model: &m,
    }];
    let opts = Options {
        grid_key: Some("us-average".into()),
        ..Options::default()
    };
    let rows = carbon::grid_sensitivity(&pairs, &opts);
    assert_eq!(rows.len(), 4);

    let fr = rows.iter().find(|r| r.key == "france").unwrap();
    let world = rows.iter().find(|r| r.key == "world").unwrap();
    assert!(fr.grams_co2e.mid < world.grams_co2e.mid);
    // Le rapport se lit « ce serait N fois moins en France » : sous la
    // référence us-average, la France doit être en dessous de 1 et le monde
    // au-dessus.
    assert!(fr.ratio.unwrap() < 1.0 && world.ratio.unwrap() > 1.0);
}

#[test]
fn la_decomposition_de_l_incertitude_est_triee_du_levier_le_plus_lourd() {
    let m = opus();
    let pairs = vec![Pair {
        tokens: tk(120_000, 8000, 5_000_000, 90_000),
        model: &m,
    }];
    let levers = carbon::uncertainty(&pairs, &Options::default());
    assert!(!levers.is_empty());
    for w in levers.windows(2) {
        assert!(
            w[0].ratio >= w[1].ratio,
            "les leviers doivent être triés décroissants"
        );
    }
    // Tous les rapports sont des amplitudes : jamais en dessous de 1.
    for l in &levers {
        assert!(l.ratio >= 1.0, "{} : rapport {} < 1", l.key, l.ratio);
    }
}

#[test]
fn effondrer_une_fourchette_prend_son_milieu_geometrique() {
    // Géométrique et non arithmétique : sur des bornes qui couvrent un ordre
    // de grandeur, la moyenne arithmétique colle à la borne haute et fausse
    // toute l'analyse de sensibilité.
    let pinned = factors::pin_range(Range::new(1.0, 100.0));
    assert!((pinned.mid - 10.0).abs() < 1e-9);
    assert_eq!(pinned.min, pinned.max);
    // Une borne nulle retombe sur l'arithmétique, faute de mieux.
    assert!((factors::pin_range(Range::new(0.0, 4.0)).mid - 2.0).abs() < 1e-9);
}

#[test]
fn les_equivalents_sont_lineaires_et_completement_definis() {
    let e = carbon::equivalents(2560.0);
    assert_eq!(e.len(), 5);
    let car = e.iter().find(|x| x.key == "car").unwrap();
    assert!(
        (car.amount - 10.0).abs() < 1e-9,
        "2560 g / 256 g par km = 10 km"
    );
    // Chaque équivalent porte sa réserve : les périmètres diffèrent, et un
    // lecteur ne doit pas pouvoir les additionner sans le savoir.
    assert!(e.iter().all(|x| !x.note.is_empty()));
}
