#!/bin/sh
# Builds the service's image from the model's folder: sh build.sh <model folder>
set -eu
model=${1:?the folder download_model.py filled}
cd "$(dirname "$0")"
test -f "$model/.snapshot-verified.json" || { echo "$model is not a checked download: run download_model.py first" >&2; exit 1; }
rm -rf publisher && mkdir publisher
cp -R "$model/source" "$model/requirements.txt" "$model/LICENSE" "$model/NOTICE" publisher/
docker build --tag causal-companion-decider .
