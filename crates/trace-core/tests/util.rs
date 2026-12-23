//! Lecture incrémentale et structure de tokens.
//!
//! La lecture incrémentale est le point le plus délicat du portage : Claude
//! Code écrit dans les journaux PENDANT qu'on les lit, et une reprise mal
//! placée fait soit perdre un enregistrement, soit le compter deux fois.

use std::io::Write;
use trace_core::util::{day_key, project_name, read_jsonl_from, since, Tokens};

fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("trace-rs-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &std::path::Path, bytes: &[u8]) {
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(bytes).unwrap();
}

fn append(path: &std::path::Path, bytes: &[u8]) {
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(bytes).unwrap();
}

#[test]
fn le_total_n_est_jamais_recalcule_a_partir_des_parties() {
    // Le fournisseur seul sait ce qu'il a facturé. Déduire `total` d'une somme
    // recompterait les tokens de cache, déjà présents dans leurs champs.
    let mut acc = Tokens::empty();
    acc.add(&Tokens {
        input: 10,
        cache_read: 100,
        total: 110,
        ..Tokens::empty()
    });
    acc.add(&Tokens {
        input: 5,
        cache_read: 50,
        total: 55,
        ..Tokens::empty()
    });
    assert_eq!(acc.total, 165);
    assert_eq!(acc.input, 15);
    assert_eq!(acc.cache_read, 150);
}

#[test]
fn une_ligne_incomplete_est_relue_entiere_a_la_passe_suivante() {
    let dir = tmp("incomplete");
    let file = dir.join("a.jsonl");
    write(&file, b"{\"n\":1}\n{\"n\":2}\n{\"n\":3");

    let mut seen = Vec::new();
    let r1 = read_jsonl_from(&file, 0, |v| seen.push(v["n"].as_i64().unwrap()));
    assert!(r1.ok);
    assert_eq!(
        seen,
        vec![1, 2],
        "la ligne tronquée ne doit pas être livrée"
    );

    // Le producteur termine la ligne, puis en écrit une autre.
    append(&file, b"}\n{\"n\":4}\n");
    let mut seen2 = Vec::new();
    let r2 = read_jsonl_from(&file, r1.offset, |v| seen2.push(v["n"].as_i64().unwrap()));
    assert!(r2.ok);
    assert_eq!(seen2, vec![3, 4], "ni perdue, ni comptée deux fois");
}

#[test]
fn un_fichier_tronque_repart_du_debut() {
    let dir = tmp("tronque");
    let file = dir.join("b.jsonl");
    write(&file, b"{\"n\":1}\n{\"n\":2}\n");
    let r1 = read_jsonl_from(&file, 0, |_| {});

    // Rotation du journal : le fichier rapetisse. L'offset d'avant ne veut
    // plus rien dire, et lire à partir de lui sauterait le nouveau contenu.
    write(&file, b"{\"n\":9}\n");
    let mut seen = Vec::new();
    let r2 = read_jsonl_from(&file, r1.offset, |v| seen.push(v["n"].as_i64().unwrap()));
    assert!(r2.ok);
    assert_eq!(seen, vec![9]);
}

#[test]
fn une_ligne_corrompue_ne_casse_pas_l_indexation() {
    let dir = tmp("corrompue");
    let file = dir.join("c.jsonl");
    write(&file, b"{\"n\":1}\npas du json\n\n{\"n\":2}\n");
    let mut seen = Vec::new();
    let r = read_jsonl_from(&file, 0, |v| seen.push(v["n"].as_i64().unwrap()));
    assert!(r.ok);
    assert_eq!(
        seen,
        vec![1, 2],
        "les lignes saines de part et d'autre passent"
    );
}

#[test]
fn un_caractere_multi_octets_coupe_par_la_frontiere_de_lecture_survit() {
    // Le découpage se fait sur les octets, précisément pour ce cas : « é »
    // s'écrit sur deux octets, et une lecture qui s'arrête entre les deux
    // planterait un caractère de remplacement si on décodait avant de couper.
    let dir = tmp("utf8");
    let file = dir.join("d.jsonl");
    let complete = "{\"p\":\"éàü\"}\n".as_bytes().to_vec();
    // On coupe au milieu du « é ».
    write(&file, &complete[..complete.len() - 6]);
    let mut seen: Vec<String> = Vec::new();
    let r1 = read_jsonl_from(&file, 0, |v| seen.push(v["p"].as_str().unwrap().into()));
    assert!(seen.is_empty(), "rien de complet à livrer");

    write(&file, &complete);
    let r2 = read_jsonl_from(&file, r1.offset, |v| {
        seen.push(v["p"].as_str().unwrap().into())
    });
    assert!(r2.ok);
    assert_eq!(seen, vec!["éàü".to_string()]);
}

#[test]
fn un_fichier_inchange_se_signale_sans_relire() {
    let dir = tmp("inchange");
    let file = dir.join("e.jsonl");
    write(&file, b"{\"n\":1}\n");
    let r1 = read_jsonl_from(&file, 0, |_| {});
    let mut count = 0;
    let r2 = read_jsonl_from(&file, r1.offset, |_| count += 1);
    assert!(r2.unchanged);
    assert_eq!(count, 0);
}

#[test]
fn un_fichier_absent_ne_fait_pas_reculer_l_offset() {
    let r = read_jsonl_from(
        std::path::Path::new("/introuvable/nulle/part.jsonl"),
        42,
        |_| {},
    );
    assert!(!r.ok);
    assert_eq!(
        r.offset, 42,
        "un balayage raté ne doit pas provoquer un recomptage"
    );
}

#[test]
fn la_cle_de_jour_est_locale_et_zero_padded() {
    // Format stable `YYYY-MM-DD` : c'est une clé d'agrégation, elle est triée
    // comme du texte.
    let k = day_key(0);
    assert_eq!(k.len(), 10);
    assert_eq!(k.as_bytes()[4], b'-');
    assert_eq!(k.as_bytes()[7], b'-');
}

#[test]
fn le_nom_de_projet_est_le_dernier_segment() {
    assert_eq!(project_name("/Users/x/Dev/Trace").as_deref(), Some("Trace"));
    assert_eq!(project_name(""), None);
}

#[test]
fn la_fenetre_glissante_recule_du_bon_nombre_d_heures() {
    assert_eq!(since(5.0, 10_000_000), 10_000_000 - 18_000_000);
}

#[test]
fn seules_les_adresses_https_connues_s_ouvrent() {
    use trace_core::util::external_url_allowed as ok;
    assert!(ok(
        "https://github.com/gdemerges/trace-token-carbon/releases"
    ));
    assert!(ok("https://ecologits.ai/latest/methodology/llm_inference/"));
    assert!(
        ok("https://GitHub.com/"),
        "l'hôte ne dépend pas de la casse"
    );

    assert!(!ok("http://github.com/"), "pas de HTTP en clair");
    assert!(!ok("file:///etc/passwd"));
    assert!(!ok("javascript:alert(1)"));
    assert!(!ok("https://evil.example/"), "hôte hors liste");
    assert!(
        !ok("https://github.com.evil.example/"),
        "un suffixe ne suffit pas"
    );
    assert!(
        !ok("https://github.com@evil.example/"),
        "des identifiants ne déguisent pas l'hôte"
    );
}

#[test]
fn une_cle_mal_formee_ne_ressort_jamais_dans_le_message_d_erreur() {
    let agent = trace_core::util::keyed_agent(std::time::Duration::from_secs(1));
    // Refusée avant toute connexion : l'adresse n'est jamais jointe.
    let error = agent
        .get("https://127.0.0.1:1/")
        .set("x-api-key", "sk-ant-admin-secret\nsuite")
        .call()
        .expect_err("un en-tête invalide");
    assert!(
        error.to_string().contains("secret"),
        "ureq recopie l'en-tête : c'est ce dont on se protège"
    );
    assert!(!trace_core::util::request_error(&error).contains("secret"));
}

#[test]
fn une_cle_ne_part_qu_en_https() {
    let agent = trace_core::util::keyed_agent(std::time::Duration::from_secs(1));
    let error = agent.get("http://127.0.0.1:1/").call().unwrap_err();
    assert_eq!(error.kind(), ureq::ErrorKind::InsecureRequestHttpsOnly);
}

#[test]
fn une_redirection_n_emporte_pas_la_cle() {
    use std::io::Read;
    // Même réglage que `keyed_agent`, sans HTTPS que ce serveur ne parle pas.
    let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let front = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (from, to) = (front.local_addr().unwrap(), target.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut s, _) = front.accept().unwrap();
        let _ = s.read(&mut [0u8; 2048]);
        write!(
            s,
            "HTTP/1.1 302 Found\r\nLocation: http://{to}/\r\nContent-Length: 0\r\n\r\n"
        )
        .unwrap();
    });
    let agent = ureq::AgentBuilder::new().redirects(0).build();
    let request = agent.get(&format!("http://{from}/")).set("x-api-key", "k");
    let response = request.call().unwrap();
    server.join().unwrap();
    assert_eq!(response.status(), 302);
    assert!(target.accept().is_err(), "le second hôte n'est pas joint");
}

#[test]
fn un_export_est_prive_et_n_ecrase_rien() {
    let path = tmp("prive").join("export.csv");
    let _ = std::fs::remove_file(&path);
    trace_core::util::write_private(&path, "un").unwrap();
    let again = trace_core::util::write_private(&path, "deux").unwrap_err();
    assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "un");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
