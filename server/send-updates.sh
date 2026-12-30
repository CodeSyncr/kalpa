#!/bin/sh
# Sends what `kalpa publish` wrote to the server, which devices then find:
#
#	KALPA_HOST=user@machine KALPA_SSH_KEY=~/key.pem server/send-updates.sh STORE
#
# STORE is a folder, or VOLUME:FOLDER for one in a Docker volume. Only files the
# server doesn't have are sent, the pieces first and what points at them last, so
# no device ever hears of a release that isn't all there.
set -eu

: "${KALPA_HOST:?set it to user@machine}"
store=${1:?which store?}
there=/srv/kalpa/updates
remote() { ssh ${KALPA_SSH_KEY:+-i "$KALPA_SSH_KEY"} -o ConnectTimeout=15 "$KALPA_HOST" "$@"; }
case $store in
*:*) inside() { docker run --rm -i -v "${store%%:*}:/w:ro" -w "/w/${store#*:}" "${KALPA_TAR_IMAGE:-debian:stable-slim}" sh -euc "$1"; } ;;
*) inside() { (cd "$store" && COPYFILE_DISABLE=1 sh -euc "$1"); } ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
inside 'find chunks releases -type f' | sort >"$tmp/all"
[ -s "$tmp/all" ] || { echo "send-updates.sh: no releases in $store" >&2; exit 1; }
remote "cd $there && find chunks releases -type f 2>/dev/null || true" | sort >"$tmp/there"
comm -23 "$tmp/all" "$tmp/there" >"$tmp/new"
echo "$(wc -l <"$tmp/new" | tr -d ' ') of $(wc -l <"$tmp/all" | tr -d ' ') files are new"
[ ! -s "$tmp/new" ] || inside 'f=$(mktemp); cat >$f; tar -cf - -T $f; rm $f' <"$tmp/new" | remote "tar -xf - --no-same-owner -C $there"

# Every piece is there now? Only then the channels.
remote "cd $there && find chunks releases -type f" | sort >"$tmp/there"
[ -z "$(comm -23 "$tmp/all" "$tmp/there")" ] || { echo "send-updates.sh: not everything arrived; run it again" >&2; exit 1; }
inside 'tar -cf - $(ls | grep -vx -e chunks -e releases)' | remote "set -e; cd $there; rm -rf .new; mkdir .new; tar -xf - --no-same-owner -C .new; cd .new; find . -type d -exec mkdir -p ../{} \;; find . -type f -exec mv {} ../{} \;; cd ..; rm -rf .new"
echo "sent; the server now has:"
remote "cd $there && ls -d */*/* | grep -v -e ^chunks -e ^releases; du -sh . | cut -f1"
