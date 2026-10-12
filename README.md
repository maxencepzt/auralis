# Auralis

Analyseur audio temps réel pour Windows, macOS et Linux, écrit en Rust : spectre, spectrogramme, oscilloscope, accordeur, niveaux et LUFS, image stéréo.

## Lancer

```
cargo run --release -p auralis-app
```

Fonctions en plus du cahier des charges :

- **Spectre multi-résolution** (option « Multi », par défaut) : FFT de 16384 points dans le grave, 4096 dans le médium, 1024 dans l'aigu, raccordées en douceur.
- **Harmoniques et clavier** : repères H2 à H16 de la note détectée et clavier de piano sous l'axe des fréquences.
- **Comparaison de deux entrées** : « Comparaison » dans les réglages du Spectre superpose une deuxième paire de canaux (« Entrée 2 ») et surligne en rouge les zones de masquage.
- **Enregistreur rétroactif** : le bouton « 30 s » de la barre du haut sauve les 30 dernières secondes en WAV dans `Musique/Auralis`.

Choisis l'entrée dans la barre du haut : « Générateur de test » pour essayer sans matériel, ou ta carte son / table de mixage, puis la paire de canaux. Les réglages de chaque écran sont dans le panneau « Réglages » à droite. Tout est mémorisé entre deux lancements (dossier de configuration de l'OS, `settings.toml`).

## ASIO (Windows)

L'exécutable Windows publié gère WASAPI et ASIO. ASIO est désactivé par défaut : coche « Pilotes ASIO » dans le panneau Réglages pour que les entrées ASIO (latence plus faible avec une table ou une carte son compatible) apparaissent dans le sélecteur d'entrée. Tant que la case est décochée, aucun pilote ASIO n'est chargé.

Pour compiler soi-même avec ASIO : `cargo run --release -p auralis-app --features asio`. Il faut `libclang` (LLVM installé, ou le paquet pip `libclang` avec `LIBCLANG_PATH` vers son dossier `clang/native`) ; le SDK ASIO de Steinberg est téléchargé automatiquement pendant la compilation.

## Organisation

- `crates/auralis-audio` : périphériques, flux, paire de canaux, générateur de test, reconnexion automatique.
- `crates/auralis-dsp` : traitement du signal pur (FFT, lissage, YIN, LUFS, stéréo…), couvert par des tests.
- `crates/auralis-app` : interface eframe/egui, rendus wgpu, écrans, réglages.

## Vérifications

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Paquets

Le workflow GitHub `Release` (à la main, ou sur un tag `v*` qui publie aussi la release GitHub) produit `auralis.exe` pour Windows (ASIO activable dans les réglages), `Auralis.app` pour macOS et une AppImage pour Linux.

Cahier des charges d'origine : `docs/cahier-des-charges.md`.
