# Loba pour Alpine Linux

## Installer (Alpine 3.25, 64 bits, avec un bureau X11 ou XWayland)

1. Activez le dépôt « community » dans `/etc/apk/repositories`.
2. Lancez : `sudo apk add --allow-untrusted ./loba-<version>-r0.apk`
3. Ouvrez Loba dans le menu, partie « Son et vidéo ».

`--allow-untrusted` est nécessaire : la clé de signature change à chaque construction.
apk installe ffmpeg, onnxruntime et les autres dépendances.

## Construire

Il faut Docker et git. Le système peut être n'importe quel Linux.

1. Enregistrez vos changements dans un commit : seul le dernier commit est construit.
2. Lancez : `./paquet/alpine/construire.sh`

Comptez environ un quart d'heure sur 4 cœurs. Les tests de Loba tournent dans Alpine avant la création du paquet.

## Pourquoi recompiler sherpa-onnx

Alpine utilise musl. La bibliothèque sherpa-onnx toute faite demande glibc. La recette la recompile donc, et
prend onnxruntime dans les paquets d'Alpine. Si la version de sherpa-onnx change dans `Cargo.toml`, changez
`_sherpa`, la somme de contrôle et la liste `source` dans `APKBUILD.modele`. La construction s'arrête
si `Cargo.lock` demande une autre version.
