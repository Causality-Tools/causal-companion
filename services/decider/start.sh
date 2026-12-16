#!/bin/sh
# Starts the service on one private address:
#   sh start.sh <model folder> <key file> <address> [port]
# The address is the machine's own on your private network, never 0.0.0.0, which answers on every network.
set -eu
model=$(cd "${1:?the model folder}" && pwd)
key=${2:?a file holding the API key}
address=${3:?the private address to answer on}
port=${4:-8000}
test "$address" != 0.0.0.0 || { echo "Name one private address, not 0.0.0.0" >&2; exit 1; }
test -f "$key" || { echo "No key file at $key" >&2; exit 1; }
key=$(cd "$(dirname "$key")" && pwd)/$(basename "$key")
cache=${DECIDER_CACHE:-$HOME/.cache/causal-companion-decider}
mkdir -p "$cache"
docker run --detach --name causal-companion-decider --restart unless-stopped --pull never --gpus all \
  --user "$(id -u):$(id -g)" --read-only --cap-drop ALL --security-opt no-new-privileges:true \
  --pids-limit 1024 --shm-size 4g --ulimit memlock=-1:-1 --tmpfs /tmp:rw,nosuid,nodev,size=2g,mode=1777 \
  --publish "$address:$port:8000" \
  --mount "type=bind,source=$model,target=/models/decider,readonly" \
  --mount "type=bind,source=$key,target=/run/secrets/api-key,readonly" \
  --mount "type=bind,source=$cache,target=/cache" \
  --log-opt max-size=20m --log-opt max-file=3 \
  causal-companion-decider
echo "Loading the model takes about 8 minutes on a DGX Spark. http://$address:$port/health answers when it is ready."
