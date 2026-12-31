#!/bin/sh
# Sends what `kalpa publish-code` wrote to the server, where Kalpa Code finds it:
#
#	KALPA_HOST=user@machine KALPA_SSH_KEY=~/key.pem server/send-code.sh STORE
#
# The files go first and the lists that name them last, so nobody is ever offered
# a file that isn't there. Files of earlier versions stay.
set -eu

: "${KALPA_HOST:?set it to user@machine}"
store=${1:?which store?}
there=/srv/kalpa/updates/code
remote() { ssh ${KALPA_SSH_KEY:+-i "$KALPA_SSH_KEY"} -o ConnectTimeout=15 "$KALPA_HOST" "$@"; }

cd "$store"
lists=
for l in library app; do
	[ ! -f $l.json ] || { [ -f $l.json.sig ] || { echo "send-code.sh: $l.json isn't signed" >&2; exit 1; }; lists="$lists $l.json $l.json.sig"; }
done
[ -n "$lists" ] || { echo "send-code.sh: nothing is published in $store" >&2; exit 1; }

# Each file with its size, so that one cut short on the way is sent again.
list='find files -type f -exec ls -ln {} + | awk "{ print \$5, \$9 }"'
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
sh -euc "$list" | sort >"$tmp/all"
remote "mkdir -p $there/files && cd $there && $list" | sort >"$tmp/there"
comm -23 "$tmp/all" "$tmp/there" | cut -d' ' -f2 >"$tmp/new"
echo "$(wc -l <"$tmp/new" | tr -d ' ') of $(wc -l <"$tmp/all" | tr -d ' ') files are new"
[ ! -s "$tmp/new" ] || COPYFILE_DISABLE=1 tar -cf - -T "$tmp/new" | remote "tar -xf - --no-same-owner -C $there"
remote "cd $there && $list" | sort >"$tmp/there"
[ -z "$(comm -23 "$tmp/all" "$tmp/there")" ] || { echo "send-code.sh: not everything arrived; run it again" >&2; exit 1; }

# shellcheck disable=SC2086 # they are names without spaces
COPYFILE_DISABLE=1 tar -cf - $lists | remote "set -e; cd $there; rm -rf .new; mkdir .new; tar -xf - --no-same-owner -C .new; mv .new/* .; rmdir .new"
echo "sent:$lists"
