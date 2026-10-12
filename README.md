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
