# Loba

Loba lit les sous-titres français d'une vidéo à voix haute, par-dessus le japonais.
Application Linux, Windows et Android, écrite en Rust avec Slint.

**[Site de Loba : vidéo de présentation et téléchargements](https://like2300.github.io/loba-app/)**

## Installer sur Linux Mint 21 ou 22

1. Ouvrez un terminal dans le dossier du fichier.
2. Lancez : `sudo apt install ./loba_0.5.1_amd64.deb`
3. Ouvrez Loba dans le menu, partie « Son et vidéo ».

Pour Alpine Linux, lisez [paquet/alpine/LISEZMOI.md](paquet/alpine/LISEZMOI.md).

## Installer sur Windows 10 ou 11 (64 bits)

1. Ouvrez `loba_0.5.1_windows.exe`.
2. Windows peut afficher « Windows a protégé votre ordinateur », car l'installateur n'a pas de signature payante.
   Cliquez sur « Informations complémentaires », puis sur « Exécuter quand même ».
3. Suivez les étapes. Le mot de passe administrateur n'est pas nécessaire. FFmpeg est compris.

## Installer sur Android (version de test)

Il faut Android 8 ou plus récent, sur un téléphone 64 bits (arm64).

1. Copiez `loba_0.5.1_android.apk` sur le téléphone et touchez le fichier.
2. Android demande d'autoriser cette source. Acceptez, puis touchez « Installer ».

La vidéo finale va à côté de l'original si Android le permet, sinon dans `Movies/Loba`.
La mise à jour se fait à la main : installez le nouvel APK par-dessus l'ancien.

## Mettre à jour

1. Au démarrage, Loba cherche une nouvelle version sur GitHub.
2. S'il en trouve une, un bandeau le dit. Cliquez sur « Mettre à jour ».
3. Donnez le mot de passe de votre session. Loba vérifie le paquet, puis l'installe.
4. Cliquez sur « Relancer ».

Sur Windows, il n'y a pas de mot de passe : « Relancer » ferme Loba, installe la version, puis l'ouvre.

Pour arrêter cette recherche, écrivez `check_updates = false` au début de `~/.config/loba/config.toml`.
Sans le paquet `.deb`, le bandeau ouvre seulement la page de la version.

## Utiliser

1. Ouvrez « Réglages », puis « Ajouter une clé ». Choisissez un fournisseur et collez votre clé.
2. Cliquez sur « + », ou déposez une vidéo dans la fenêtre. Loba lit le nom de l'animé dans la vidéo, sinon dans le nom du fichier.
3. Vérifiez la source des sous-titres. Loba choisit seul ceux qui sont dans la vidéo ou à côté.
4. Pour des sous-titres incrustés, vérifiez le rectangle ou tracez-le.
5. Vérifiez les personnages et les voix.
6. Cliquez sur « Créer la version française ».

Sans sous-titres, l'IA écoute la vidéo et la traduit. Loba crée alors un fichier ASS à côté de la
vidéo, avec le nom des personnages. Vous pouvez le corriger, par exemple avec Aegisub, puis le
déposer dans Loba. Google sépare les voix de façon fiable jusqu'à deux personnes environ. Vérifiez
donc les personnages.

Vous pouvez quitter cette page pendant la création. L'avancement reste visible sur l'accueil.

La vidéo finale est à côté de l'original : `<nom> - VF Loba.mkv`. L'original ne change pas.

## Clés et quotas

| Fournisseur | Ce qu'il sait faire dans Loba |
| --- | --- |
| Google Gemini | texte, images, son, écoute, voix |
| Mistral | texte, images, écoute, voix |
| OpenRouter | texte, images, son |
| DeepSeek, Qwen, Z.ai | texte, images |

- Ajoutez autant de clés que vous voulez. Loba les essaie de haut en bas. Quota fini : il prend la suivante.
- En Europe (EEE, Suisse, Royaume-Uni), Google demande un service payant : utilisez une clé d'un projet avec
  facturation active. Voir les [conditions de l'API Gemini](https://ai.google.dev/gemini-api/terms).
- Chez Google, le quota appartient au projet. Deux clés du même projet partagent un seul quota.
- Chaque compte Mistral ouvre certains modèles. Loba les teste et prend le meilleur modèle ouvert. Un petit modèle
  de texte passe après les autres clés. Un compte limité a une seule voix française : Marie.
- Un personnage principal a une voix Gemini. Sans quota, Mistral donne une voix provisoire.
- L'accueil montre l'état de chaque clé. Loba compte ses propres demandes : les fournisseurs ne donnent
  pas le quota qui reste.
- Dans le menu d'une vidéo, « ⋯ », vous pouvez remettre la vraie voix quand le quota revient.
- Pour toujours attendre la vraie voix, activez le réglage « Attendre la vraie voix » dans « Réglages ».

## Sous-titres déjà présents

- Loba prend d'abord le français, puis le texte, puis les images (Blu-ray, DVD).
- Des sous-titres dans une autre langue sont traduits. Seul le texte part vers l'IA.
- La lecture d'une piste en français ne demande aucun quota.
- Loba cherche aussi un texte incrusté en bas de l'image, sans IA. C'est une proposition : vérifiez-la.

## Animés et voix gardées

- Chaque animé a sa cover, ses vidéos et ses voix. Loba cherche la cover sur AniList avec le nom de l'animé.
  Vous pouvez en choisir une autre, ou déposer votre image sur sa page.
  Linux Mint 21 ne lit pas les images AVIF : prenez du JPEG, du PNG ou du WebP.
- Un personnage connu garde sa voix dans les vidéos suivantes. Les noms comme « Homme 1 » ne sont pas gardés.
- Retirer une vidéo ou un animé n'efface aucun fichier vidéo.

## Lecteur

| Touche | Action |
| --- | --- |
| Espace | lecture, pause |
| ← → | 10 secondes en arrière, en avant |
| ↑ ↓ | volume |
| M | couper le son |
| F | plein écran |
| S | passer l'opening ou l'ending |
| N | vidéo suivante |
| I | petite fenêtre |
| Échap | quitter |

Loba repère les openings avec les chapitres de la vidéo, ou avec la musique commune à deux épisodes du
même animé. Il faut donc souvent deux épisodes. Sinon, l'icône « +90 s » avance d'un opening.
Sur Alpine Linux, seuls les chapitres servent : le FFmpeg d'Alpine ne sait pas comparer la musique.

## Petite fenêtre

1. Pendant la lecture, appuyez sur I, ou réduisez la fenêtre de Loba.
2. La vidéo continue dans une petite fenêtre au-dessus des autres. Déplacez-la, ou tirez son coin.
3. Vous pouvez fermer la grande fenêtre. La petite reste.
4. Double-cliquez sur la petite fenêtre pour revenir à la grande.

## Mot de passe

Le mot de passe cache des animés ou des vidéos dans Loba. Il ne chiffre pas les fichiers : ils restent
lisibles dans leur dossier. En cas d'oubli, fermez Loba, ouvrez `~/.local/share/loba/bibliotheque.json`,
et remplacez la valeur de `password` par `null`. Loba demande un nouveau mot de passe au prochain verrou.

Au premier usage d'une voix locale, Loba télécharge environ 130 Mo.

## Ce qui part sur Internet

- Aux fournisseurs de vos clés : le texte des sous-titres. Selon le cas, aussi le son japonais ou des images
  de la zone choisie. Avec une clé gratuite, un fournisseur peut utiliser ces données pour ses produits.
- À AniList : le nom de l'animé seulement, pour trouver sa cover.
- À GitHub : le téléchargement des voix locales, une seule fois, et la recherche d'une nouvelle version au
  démarrage. Loba n'envoie aucune donnée sur vous ni sur vos vidéos.
- À l'auteur de Loba (service Supabase) : seulement le texte écrit dans « Signaler un contenu », avec la version.

## Fichiers

- Clés et réglages : `~/.config/loba/config.toml` (lisible par vous seul, non chiffré).
- Voix locales : `~/.local/share/loba/voix`
- Animés, voix gardées et historique : `~/.local/share/loba/bibliotheque.json`
- Cache : `~/.cache/loba`. Il évite de payer deux fois la même voix. Vous pouvez l'effacer.

Sur Windows, les réglages sont dans `%APPDATA%\Loba`, et le reste dans `%LOCALAPPDATA%\Loba`.

Réglages du fichier `config.toml` : `text_model`, `tts_model`, `transcribe_model`, `mistral_tts_model`,
`mistral_transcribe_model`, et `duck_level`
(volume du japonais pendant la voix, de 0 à 1).

## Compiler

    sudo apt install build-essential pkg-config libasound2-dev libfontconfig-dev ffmpeg
    cargo test --release
    cargo build --release
    ./paquet/creer-deb.sh

`LOBA_API_URL`, `LOBA_ANILIST_URL`, `LOBA_UPDATE_URL` et `LOBA_REPORT_URL` remplacent les adresses des services, pour tester avec de faux serveurs.
`loba --aide` montre le mode sans fenêtre.

### Windows

1. Sous Linux, lancez `android/ffmpeg.sh windows`. Copiez `ffmpeg.exe` et `ffprobe.exe` dans `target\ffmpeg`.
2. Sous Windows, installez Rust, Visual Studio Build Tools, Python et Inno Setup 6.
3. Lancez `paquet\windows\construire.ps1`. `essai.ps1` installe, ouvre, met à jour et retire Loba : ne le lancez pas
   sur un ordinateur où vous utilisez Loba.

GitHub fait ces étapes à chaque changement. `LOBA_DATA` donne un autre dossier de données, pour les tests.

### Android

Il faut le SDK Android (plateforme 36), le NDK 30 ou plus récent, Java 17 et Gradle 8.

1. Donnez les chemins : `export ANDROID_HOME=... ANDROID_NDK_HOME=...`
2. Lancez `android/compiler.sh`. La première fois, il compile aussi FFmpeg.
3. L'APK est dans `android/app/build/outputs/apk/release/`.

`android/compiler.sh x86_64` compile pour l'émulateur. Pour signer avec votre clé, donnez `LOBA_KEYSTORE` et
`LOBA_KEYSTORE_PASSWORD` (alias `loba`). Sinon, l'APK a une clé de test : une autre clé demande de réinstaller l'app.

## Publier une version

1. Changez `version` dans `Cargo.toml`, puis lancez `cargo build` pour mettre `Cargo.lock` à jour.
2. Fusionnez dans `main`. GitHub teste, fabrique les paquets et prépare la version en brouillon.
   Le texte de la version vient de `paquet/version.md`.
3. Ajoutez au brouillon l'APK Android signé, `loba_<version>_android.apk`. Il doit toujours avoir la même signature.
   Le nom est important, car le site le cherche.
4. Publiez le brouillon. L'app et le site proposent alors la nouvelle version.

## Site

Le site de présentation est dans `docs/`, sans étape de fabrication. Pour le voir : `python3 -m http.server -d docs`.
L'action `.github/workflows/site.yml` le met en ligne sur https://like2300.github.io/loba-app/ à chaque changement sur `main`,
quand le dépôt est public. À régler une fois : « Settings », « Pages », « Source », « GitHub Actions ».
Google Analytics : mettre l'identifiant `G-…` dans la balise `mesure` de `docs/index.html`. Vide, le site ne mesure rien.
Les boutons prennent les fichiers de la dernière version publiée. Le texte de la licence est copié de `LICENSE`.

## Licences

Loba a sa propre licence : usage personnel et local seulement. Elle interdit de publier en ligne les vidéos
créées avec Loba. Le texte complet est dans `LICENSE` et dans « Réglages », « Conditions d'utilisation ».
Les versions 0.4.1 et antérieures restent sous GPL-3.0.

Interface : Slint. Moteur vocal : sherpa-onnx (Apache-2.0), sans espeak-ng. Voix locales : Supertonic 3 ;
leur licence est à côté des voix. Les licences des composants sont dans `paquet/licences`, et dans
`android/licences` pour FFmpeg, livré dans l'APK et sur Windows. `paquet/windows/licences` complète pour Windows.

[![Made with Slint](paquet/made-with-slint.svg)](https://slint.dev)
