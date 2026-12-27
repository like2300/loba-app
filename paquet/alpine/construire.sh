#!/bin/sh
# Crée loba-<version>-r0.apk dans un conteneur Alpine. Il faut Docker, sur n'importe quel Linux.
# Le code pris est celui du dernier commit git.
# Options : ALPINE_IMAGE (image de départ), ALPINE_CACHE (archives déjà téléchargées),
# DOCKER_OPTIONS (options en plus pour docker run).
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cache=${ALPINE_CACHE:-$PWD/target/alpine/archives}
travail=$PWD/target/alpine/paquet
rm -rf "$travail"
mkdir -p "$travail" "$cache"
sed "s/@VERSION@/$version/" paquet/alpine/APKBUILD.modele > "$travail/APKBUILD"
git archive --format=tar.gz --prefix="loba-$version/" -o "$travail/loba-$version.tar.gz" HEAD

# shellcheck disable=SC2086
docker run --rm -i ${DOCKER_OPTIONS:-} -v "$travail:/paquet" -v "$cache:/var/cache/distfiles" \
	-e PROPRIO="$(id -u):$(id -g)" "${ALPINE_IMAGE:-alpine:3.25}" sh -eu <<'DANS_ALPINE'
apk add -q alpine-sdk
adduser -D loba
addgroup loba abuild
chown -R loba /paquet /var/cache/distfiles
# Clé d'un seul usage : le paquet s'installe avec --allow-untrusted.
su loba -c 'abuild-keygen -an'
find /home/loba -name '*.rsa.pub' -exec cp {} /etc/apk/keys/ \;
fin=0
su loba -c 'cd /paquet && abuild checksum && abuild -r -P /paquet/sortie' || fin=$?
chown -R "$PROPRIO" /paquet /var/cache/distfiles
exit "$fin"
DANS_ALPINE

find "$travail/sortie" -name "loba-$version-r*.apk" -exec cp {} . \;
ls -l "loba-$version"-r*.apk
