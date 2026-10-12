# Auralis

Analyseur audio temps réel pour Windows, macOS et Linux, écrit en Rust : spectre, spectrogramme, oscilloscope, accordeur, niveaux et LUFS, image stéréo.

## Lancer

```
cargo run --release -p auralis-app
```

Choisis l'entrée dans la barre du haut : « Générateur de test » pour essayer sans matériel, ou ta carte son / table de mixage, puis la paire de canaux. Les réglages de chaque écran sont dans le panneau « Réglages » à droite. Tout est mémorisé entre deux lancements (dossier de configuration de l'OS, `settings.toml`).

## ASIO (Windows, optionnel)

La version standard utilise WASAPI. Pour ajouter les pilotes ASIO (latence plus faible avec une interface compatible) :

```
cargo run --release -p auralis-app --features asio
```

Il faut `libclang` pour compiler : soit LLVM installé, soit le paquet pip `libclang` avec la variable `LIBCLANG_PATH` qui pointe vers son dossier `clang/native`. Le SDK ASIO de Steinberg est téléchargé automatiquement pendant la compilation. Les entrées WASAPI restent disponibles dans la même version.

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

Le workflow GitHub `Release` (sur un tag `v*` ou à la main) produit `auralis.exe` et `auralis-asio.exe` pour Windows, `Auralis.app` pour macOS et une AppImage pour Linux.

Cahier des charges d'origine : `docs/cahier-des-charges.md`.
