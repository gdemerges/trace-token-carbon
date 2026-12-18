//! Collecteur Codex : le modèle vient de lignes `turn_context`.

use trace_core::collectors::{codex_cli, CollectorState};

#[test]
fn le_modele_se_lit_sur_la_ligne_turn_context() {
    let dir = std::env::temp_dir().join(format!("trace-codex-{}", std::process::id()));
    let sessions = dir.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let turn = |model: &str, output: i64| {
        format!(
            concat!(
                r#"{{"type":"turn_context","payload":{{"cwd":"/x/trace","model":"{}"}}}}"#,
                "\n",
                r#"{{"timestamp":"2026-12-01T10:00:00Z","type":"event_msg","payload":{{"type":"token_count","#,
                r#""info":{{"last_token_usage":{{"input_tokens":100,"cached_input_tokens":40,"output_tokens":{}}}}}}}}}"#,
                "\n"
            ),
            model, output
        )
    };
    let text = turn("gpt-6-luna", 5) + &turn("gpt-5.6-terra", 7);
    std::fs::write(sessions.join("rollout-a.jsonl"), text).unwrap();

    let out = codex_cli::collect(dir.to_str(), &CollectorState::default());
    let _ = std::fs::remove_dir_all(&dir);
    let seen: Vec<_> = out
        .events
        .iter()
        .map(|e| (e.model.as_str(), e.tokens.input, e.tokens.output))
        .collect();
    assert_eq!(seen, vec![("gpt-6-luna", 60, 5), ("gpt-5.6-terra", 60, 7)]);
}
