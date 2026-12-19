# TRACE

Application de barre de menus (Rust + Tauri) et CLI qui mesurent les tokens, les
limites et l'empreinte carbone des outils d'IA. Dépôt **public**. Le README
décrit le comportement et ses raisons ; CONTRIBUTING, les conventions.

## Vérifier avant un commit

```bash
cargo fmt --all
cargo clippy --workspace --all-targets   # zéro avertissement : la CI les refuse
cargo test
npm run lint
npm test
```

Voir le résultat : `cargo run -p trace-app`, `cargo run -p trace-cli`, ou
`cargo run -p trace-core --example dump -- snapshot` (le JSON de l'interface,
sans rien écrire).

## Où est quoi

- `crates/trace-core/` : toute la logique, sans Tauri ni interface.
- `crates/trace-cli/` : le binaire `trace`.
- `src-tauri/` : fenêtres, icône, commandes IPC. Une commande se déclare à trois
  endroits : `commands.rs`, `lib.rs` (`generate_handler!`) et `bridge.js`.
- `src/renderer/` : HTML/CSS/JS natif, sans étape de build. Un module par carte
  dans `dashboard/cards/` ; l'état est dans le `ctx` de `dashboard.js`, jamais
  dans une carte.
- `src/i18n/` : `fr.json` et `en.json`, mêmes clés et mêmes paramètres.

## Règles qui ne se devinent pas

- **L'index réel est irreconstructible** (`~/Library/Application Support/TRACE/index.db`,
  `%APPDATA%\TRACE` sous Windows) : il garde des mois que Claude Code a purgés.
  Ne jamais le supprimer ni le vider. Essayer une écriture se fait avec
  `TRACE_HOME=<dossier temporaire>`.
- **Ne jamais compter deux fois** : avant de toucher à un collecteur, à
  `provenance.rs` ou à `history.rs`, lire « Never double-counting » du README.
- **Un chiffre non mesurable ne s'affiche pas.** Pas de tarif, de mix ni de
  facteur inventé : toute constante carbone a une source dans `carbon/sources.rs`.
- **Un prix qui change** : l'ancien va dans `FORMER_RATES` avec sa date, le
  nouveau dans `REGISTRY`. Une simple correction de relevé ne laisse pas
  d'ancien tarif. Avancer `PRICES_READ_ON` à chaque relecture des grilles.
- Un champ JSON contenant un sigle (`costUSD`, `gramsCO2e`) se renomme à la main
  (`#[serde(rename)]`), et `tests/ipc_shape.rs` le vérifie.
- Un champ ajouté à l'instantané s'ajoute aussi à `test/fixtures/snapshot.json`,
  toujours anonymisé.
- Les tests qui chargent une configuration appellent
  `trace_core::secrets::use_memory_backend()` : jamais le vrai trousseau.
- Tout HTML interpolé passe par `esc()` ; le lint l'impose.

## Publier

La version est dans `package.json`, `src-tauri/tauri.conf.json` et les
`Cargo.toml`. Pousser un tag `vX.Y.Z` construit tout dans une release
**brouillon**, à publier à la main une fois les fichiers vérifiés.
