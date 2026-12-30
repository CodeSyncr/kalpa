#!/bin/sh
# Builds kalpa-server and runs it on a machine with Docker Swarm and Traefik, set
# up the way Dokploy does it:
#
#	KALPA_HOST=user@machine KALPA_SSH_KEY=~/key.pem server/deploy.sh
#
# The first time it also makes the folders, the secret, the service and the route.
# After that it only changes the program, and Docker goes back to the one before
# if the new one isn't healthy. It touches nothing else on the machine.
set -eu

: "${KALPA_HOST:?set it to user@machine}"
domain=${KALPA_DOMAIN:-kalpa.nimbusgo.space}
here=$(cd "$(dirname "$0")" && pwd)
token=$here/../keys/reports-token.key # git ignores *.key
version=$(git -C "$here" rev-parse --short=12 HEAD)
[ -z "$(git -C "$here" status --porcelain -- .)" ] || version=$version-changed-$(date +%Y%m%d%H%M%S)
remote() { ssh ${KALPA_SSH_KEY:+-i "$KALPA_SSH_KEY"} -o ConnectTimeout=15 "$KALPA_HOST" "$@"; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
case $(remote uname -m) in
x86_64) arch=amd64 ;;
aarch64) arch=arm64 ;;
*) echo "deploy.sh: unknown machine" >&2; exit 1 ;;
esac
echo "building $version for linux/$arch"
(cd "$here" && CGO_ENABLED=0 GOOS=linux GOARCH=$arch go build -trimpath -ldflags "-s -w" -o "$tmp/kalpa-server" ./cmd/kalpa-server)
cp "$here/Dockerfile" "$tmp/"

# What reading reports takes. Made once, kept here and in Docker's secrets.
if ! remote sudo docker secret inspect kalpa-reports-token >/dev/null 2>&1; then
	[ -s "$token" ] || (umask 077 && openssl rand -hex 32 >"$token")
	remote sudo docker secret create kalpa-reports-token - <"$token" >/dev/null
	echo "made the secret; its copy is in keys/reports-token.key"
fi

cat >"$tmp/kalpa.yml" <<EOF
# Written by server/deploy.sh in the Kalpa repository.
http:
  routers:
    kalpa:
      rule: Host(\`$domain\`)
      entryPoints: [websecure]
      service: kalpa
      tls:
        certResolver: letsencrypt
    kalpa-http:
      rule: Host(\`$domain\`)
      entryPoints: [web]
      middlewares: [kalpa-https]
      service: kalpa
  middlewares:
    kalpa-https:
      redirectScheme:
        scheme: https
        permanent: true
  services:
    kalpa:
      loadBalancer:
        servers:
          - url: http://kalpa-server:8090
EOF

cat >"$tmp/install.sh" <<'EOF'
set -eu
image=$1 net=dokploy-network
docker build -q -t "$image" . >/dev/null
install -d -m 755 /srv/kalpa
install -d -m 755 -o "$SUDO_UID" -g "$SUDO_GID" /srv/kalpa/updates
install -d -m 700 -o 65532 -g 65532 /srv/kalpa/reports
if docker service inspect kalpa-server >/dev/null 2>&1; then
	docker service update --detach=false --no-resolve-image --image "$image" kalpa-server
else
	docker service create --detach=false --no-resolve-image --name kalpa-server --network "$net" \
		--env KALPA_PROXIES="$(docker network inspect "$net" --format '{{(index .IPAM.Config 0).Subnet}}')" \
		--secret source=kalpa-reports-token,target=kalpa-reports-token,uid=65532,gid=65532,mode=0400 \
		--mount type=bind,source=/srv/kalpa/updates,target=/updates,readonly \
		--mount type=bind,source=/srv/kalpa/reports,target=/reports \
		--read-only --cap-drop ALL --limit-memory 512M --limit-cpu 1 \
		--update-order start-first --update-monitor 20s --update-failure-action rollback \
		--log-driver json-file --log-opt max-size=10m --log-opt max-file=3 \
		"$image"
fi
route=/etc/dokploy/traefik/dynamic/kalpa.yml
cmp -s kalpa.yml "$route" || install -m 644 kalpa.yml "$route"
# Keep the last three programs.
docker images kalpa-server --format '{{.Repository}}:{{.Tag}}' | tail -n +4 | xargs -r docker rmi >/dev/null 2>&1 || true
EOF

COPYFILE_DISABLE=1 tar -C "$tmp" -czf - . | remote "set -e; d=\$(mktemp -d); trap 'rm -rf \$d' EXIT; tar -xzf - -C \$d; cd \$d; sudo sh install.sh kalpa-server:$version"
echo "kalpa-server $version runs at https://$domain"
