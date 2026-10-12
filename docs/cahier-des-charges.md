# Projet Ondes : analyseur audio temps réel (application de bureau en Rust)

> Projet renommé **Auralis** le 12/10/2026. Le texte ci-dessous est la demande d'origine, inchangée.

## Contexte

Je fais de la musique avec des synthétiseurs branchés sur une table de mixage. La table renvoie le son à l'ordinateur en USB, elle apparaît comme une carte son classique. Je veux une application de bureau native (pas une application web) qui affiche en direct tous les outils d'analyse audio, avec des visuels beaux et lisibles, du niveau des plugins pros (FabFilter Pro-Q, iZotope Insight).

Systèmes visés : Windows d'abord (c'est là que je teste), puis macOS et Linux avec le même code. Tout ce qui dépend de l'OS doit passer par une abstraction.

L'application s'appelle **Ondes**. Interface en français, code (noms, commentaires) en anglais.

## Stack imposée

- Rust stable, workspace Cargo.
- Capture audio : `cpal` (WASAPI sur Windows, CoreAudio sur macOS, ALSA sur Linux). Pas d'ASIO pour l'instant, on pourra activer la feature plus tard.
- FFT : `realfft`.
- Transfert callback audio → analyse : `rtrb` (ring buffer SPSC sans verrou).
- Sonie (LUFS, LRA, true peak) : `ebur128`.
- Transfert analyse → UI : `triple_buffer` (ou `arc-swap` si plus adapté), jamais de `Mutex` partagé avec le callback audio.
- Interface : `eframe` / `egui` avec le backend `wgpu`. Les visualisations lourdes (spectre, spectrogramme, oscilloscope, goniomètre) sont dessinées en wgpu via les callbacks `egui_wgpu` avec des shaders WGSL. Les panneaux et réglages restent en egui.
- Réglages persistants : `serde` + `toml`, fichier dans le dossier de config de l'OS (`directories`).
- Logs : `tracing`.

Prends les dernières versions stables. Les API d'egui, eframe et wgpu changent souvent : vérifie la doc (docs.rs, exemples officiels) avant d'écrire du code au lieu de te fier à ta mémoire.

## Architecture

Workspace en trois crates :

- `crates/ondes-audio` : liste des périphériques d'entrée, ouverture du flux, choix de la paire de canaux (la table peut exposer plus de 2 entrées), conversion en `f32`, gestion du débranchement et de la reconnexion automatique.
- `crates/ondes-dsp` : code pur, sans I/O ni dépendance à l'UI. Fenêtrage, FFT, lissage par fraction d'octave, pente d'affichage, moyennage, maintien des crêtes, colonnes de spectrogramme (échelles log, mel, linéaire), détection de hauteur (YIN), corrélation de phase, balance, largeur stéréo par bande, peak/RMS, Mid/Side, LUFS via `ebur128`. Couvert par des tests.
- `crates/ondes-app` : application eframe, renderers wgpu, écrans, réglages, persistance.

Trois threads :

1. **Callback audio (cpal)** : copie les échantillons dans le ring buffer, rien d'autre. Interdits : allocation, verrou, log, `println!`, appel bloquant, `panic`.
2. **Thread d'analyse** : lit le ring buffer, calcule toutes les analyses par pas de hop FFT, publie un snapshot pour l'UI. Les buffers sont alloués une fois au démarrage ou au changement de réglage.
3. **Thread UI** : lit le dernier snapshot et dessine à la fréquence de l'écran (vsync), avec un repaint continu tant que le flux tourne.

Spectrogramme : texture GPU circulaire, on n'envoie que les nouvelles colonnes avec `write_texture` (pas de réupload complet à chaque image), le défilement se fait par décalage d'UV dans le shader. La palette de couleurs est une petite texture 1D appliquée dans le shader.

Ajoute un **générateur de test intégré** (sinus, dents de scie, carré, bruit rose, balayage de fréquence, réglage de fréquence et de niveau) sélectionnable comme source à la place d'une entrée réelle, pour pouvoir développer et tester sans la table.

## Design system

Thème sombre unique. Reprends ces valeurs telles quelles.

Couleurs :
- Fond de l'app `#0B0D11`, barre du haut `#0F1217`, panneaux `#12161C` avec bordure `#222832` et rayon 10 px, fond des zones d'analyse `#0E1116`, lignes de grille `#1A2028`.
- Texte principal `#E6E9EE`, secondaire `#C9D1DB`, discret `#8A93A3`.
- Signal direct `#4FD1E8` (avec un léger glow et un remplissage en dégradé vers le transparent sous les courbes).
- Crêtes, cibles, canal droit `#F2A93B`.
- Alerte `#F0605D`.
- Courbe de référence `#8A93A3` en pointillés.
- Vumètres : dégradé `#1F5B8F` → `#4FD1E8` jusqu'à −18 dBFS, `#F2A93B` de −18 à −6 dBFS, `#F0605D` au-dessus de −6 dBFS.

Palettes du spectrogramme (du plus faible au plus fort) :
- Glace : `#0B0D12`, `#13234A`, `#1F5B8F`, `#2FA7C6`, `#8EE3D0`, `#F2C46B`, `#FFF4D6`
- Magma : `rgb(6,4,16)`, `rgb(40,11,84)`, `rgb(101,21,110)`, `rgb(159,42,99)`, `rgb(212,72,66)`, `rgb(245,125,21)`, `rgb(252,240,164)`
- Gris : `rgb(10,11,14)`, `rgb(34,37,44)`, `rgb(66,71,82)`, `rgb(104,110,122)`, `rgb(150,156,166)`, `rgb(200,204,210)`, `rgb(246,247,249)`

Typographie : IBM Plex Sans pour l'interface, IBM Plex Mono pour toutes les valeurs numériques et les axes. Les deux polices sont embarquées dans le binaire (licence OFL). Titres de panneaux en majuscules espacées, 12 px, semi-gras. Les choix courts (taille FFT, canal, mode) sont des contrôles segmentés.

Mouvement : les valeurs affichées sont lissées (montée rapide, retombée progressive, environ 12 dB/s pour les vumètres), pas de saccades ni de clignotement.

## Écrans

Structure commune : barre du haut avec le logo « Ondes », le sélecteur d'entrée, le sélecteur de paire de canaux, des pastilles fréquence d'échantillonnage et taille de buffer avec la latence en ms, un indicateur « En direct », un bouton pour figer l'affichage et un bouton de réglages. Menu latéral à gauche avec les 7 écrans ci-dessous, et en bas du menu : CPU, images/seconde, latence d'affichage.

1. **Vue d'ensemble** : grand spectre, spectrogramme sur 8 s en dessous. Colonne de droite : niveaux (barres L/R + momentané, court terme, intégré, true peak), stéréo (mini goniomètre, corrélation, balance), accordeur compact (note, Hz, cents).

2. **Spectre** : axe log 20 Hz – 20 kHz, 0 à −96 dB. Courbe directe, courbe des crêtes, courbe de référence figée « B ». Curseur au survol qui affiche fréquence, niveau et note la plus proche. Étiquette sur la fondamentale détectée. Repères de notes Do1 à Do8 sous l'axe des fréquences.
   Réglages : taille FFT 2048 / 4096 / 8192 / 16384 (afficher la résolution en Hz et la durée de fenêtre), fenêtre Hann / Blackman-Harris / Flat-top, lissage aucun / 1/3 / 1/6 / 1/12 / 1/24 d'octave, pente 0 / 3 / 4,5 dB/oct, canal L+R / L / R / Mid / Side, moyennage 0 à 2000 ms, maintien des crêtes, repères de notes, bouton « Figer comme référence B ».

3. **Spectrogramme** : 12 s par défaut, axe vertical avec notes et Hz, barre de légende des couleurs, tête de lecture lumineuse sur le bord droit.
   Réglages : palette Glace / Magma / Gris (aperçu de la palette sur chaque bouton), échelle log / mel / linéaire, durée de 2 à 60 s, plage dynamique de 48 à 144 dB, défilement horizontal ou vertical.

4. **Oscilloscope** : grille 10 × 8 divisions, trace gauche en cyan et droite en ambre avec glow et persistance façon phosphore, ligne pointillée du niveau de déclenchement avec un marqueur « T ».
   Déclenchement « Note » : la fenêtre se cale sur la période détectée par YIN pour que l'onde reste immobile, c'est le mode par défaut. Aussi « Front montant » et « Libre ». Affichage superposé, séparé ou X-Y. Base de temps 0,5 à 10 ms/div, niveau de déclenchement, persistance, gain automatique.
   Sous l'écran : fréquence, période, crête à crête en dBFS, offset DC.

5. **Niveaux & LUFS** : barres verticales L, R, Mid, Side (RMS en remplissage, trait pour la crête maintenue), échelle −60 à 0 dBFS, compteur de clips. Valeurs : momentané (400 ms), court terme (3 s), intégré avec sa durée, true peak max, LRA, écart à la cible. Historique sur 60 s (court terme et momentané) avec une bande de tolérance ±1 LU autour de la cible.
   Réglages : cible Streaming −14 / Club −9 / Broadcast EBU −23 / aucune, échelle dBFS / K-14 / K-20, maintien des crêtes 1 s / 3 s / infini, bouton de remise à zéro de l'intégré.

6. **Stéréo** : goniomètre en losange avec axes M, S, L, R et persistance du nuage, corrélation de −1 à +1 (dégradé rouge → ambre → cyan), balance, largeur stéréo et corrélation par bande (graves < 200 Hz, médiums 200 Hz – 4 kHz, aigus > 4 kHz), message de compatibilité mono avec alerte si la corrélation passe sous 0.
   Réglages : mode Lissajous / polaire, persistance, zoom, gain automatique, alerte mono.

7. **Accordeur** : jauge en arc de −50 à +50 cents, zone ±5 cents surlignée, aiguille avec glow, grande note en notation française (Do, Ré, Mi…) avec l'octave, fréquence mesurée, écart en cents, fréquence cible. Spectre des harmoniques H1 à H16 (timbre du son). Historique de justesse sur 10 s (±25 cents).
   Réglages : La4 de référence de 415 à 466 Hz (440 par défaut), notation Do Ré Mi / C D E, plage auto / basse 30–500 Hz / lead 80–4000 Hz, algorithme YIN / autocorrélation / pic FFT, canal L+R / L / R.

Toutes les mises en page doivent rester propres quand on redimensionne la fenêtre (taille minimale raisonnable, panneaux qui se réorganisent).

## Exigences de qualité

- Affichage fluide à 60 images/s minimum, viser la fréquence de l'écran. Moins de 10 % de CPU sur une machine moyenne avec tous les outils actifs.
- Latence son → affichage inférieure à 30 ms, hors durée de la fenêtre FFT.
- Aucun `panic` dans le chemin audio. Si la table est débranchée : message clair dans l'interface et reconnexion automatique quand elle revient.
- Mémoriser entre deux lancements : dernier périphérique, paire de canaux, écran actif, réglages de chaque outil, taille de la fenêtre.
- `cargo fmt`, `cargo clippy -- -D warnings` et tous les tests doivent passer. CI GitHub Actions sur `windows-latest`, `macos-latest` et `ubuntu-latest`.
- TDD sur `ondes-dsp`, avec des signaux synthétiques. Au minimum :
  - sinus 1 kHz → pic dans le bon bin FFT (±1 bin) ;
  - sinus à −20 dBFS crête → RMS à −23,01 dBFS ;
  - sinus 110 Hz → YIN donne 110 Hz à ±1 cent, et La2 en notation française ;
  - L = R → corrélation +1 ; L = −R → corrélation −1 ; L seul → balance à fond à gauche ;
  - sinus 1 kHz stéréo à −23 dBFS → −23,0 LUFS (±0,1) ;
  - lissage 1/3 d'octave d'un bruit rose → courbe plate à ±1 dB avec la pente 3 dB/oct.

## Plan de travail

1. Capture audio, sélection du périphérique et des canaux, générateur de test, vumètres peak/RMS, coquille de l'interface (barre du haut, menu, design system, polices).
2. Écran Spectre complet.
3. Écran Spectrogramme (rendu wgpu).
4. Oscilloscope et accordeur (YIN partagé entre les deux).
5. Niveaux & LUFS, puis Stéréo.
6. Vue d'ensemble, persistance des réglages, finitions, puis packaging : exécutable Windows avec icône, ensuite `.app` macOS et AppImage Linux.

## Décisions validées (12/10/2026)

- Le spectrogramme reprend la taille FFT, la fenêtre et le canal de l'écran Spectre.
- Une seule texture GPU de 60 s pour le spectrogramme, partagée par la Vue d'ensemble (8 s) et l'écran Spectrogramme (2–60 s).
- Déclenchement « Note » : repli sur « Front montant » quand YIN ne trouve pas de hauteur.
- RMS non pondéré, sans le +3 dB AES-17 ; K-14 et K-20 utilisent le même RMS.
- Le générateur apparaît comme l'entrée « Générateur de test » dans le sélecteur d'entrée.
- Hop d'analyse fixe de 256 échantillons.
