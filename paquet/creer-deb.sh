#!/bin/sh
# Crée loba_<version>_amd64.deb à partir de target/release/loba.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
racine=$(mktemp -d)
trap 'rm -rf "$racine"' EXIT
chmod 755 "$racine"
install -Dm755 target/release/loba "$racine/usr/bin/loba"
install -Dm644 paquet/loba.desktop "$racine/usr/share/applications/loba.desktop"
install -Dm644 paquet/loba.svg "$racine/usr/share/icons/hicolor/scalable/apps/loba.svg"
for icone in paquet/icones/hicolor/*/apps/loba.png; do
    install -Dm644 "$icone" "$racine/usr/share/icons/${icone#paquet/icones/}"
done
install -Dm644 LICENSE "$racine/usr/share/doc/loba/copyright"
install -Dm644 -t "$racine/usr/share/doc/loba/licences" paquet/licences/*.txt
install -Dm644 README.md "$racine/usr/share/doc/loba/README.md"
mkdir "$racine/DEBIAN"
cat > "$racine/DEBIAN/control" <<FIN
Package: loba
Version: $version
Architecture: amd64
Maintainer: Loba <loba@localhost>
Installed-Size: $(du -sk "$racine/usr" | cut -f1)
Depends: libc6 (>= 2.35), libstdc++6 (>= 12), libasound2 | libasound2t64, libfontconfig1, libfreetype6, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon-x11-0, ca-certificates, ffmpeg, zenity
Recommends: xdg-utils, pkexec | policykit-1
Section: video
Priority: optional
Description: Voix française pour les vidéos sous-titrées
 Loba lit les sous-titres français à voix haute, par-dessus le japonais.
FIN
dpkg-deb --root-owner-group --build "$racine" "loba_${version}_amd64.deb"
