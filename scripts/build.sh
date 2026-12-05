#!/usr/bin/env bash
# Rebuild data/report.json and site/index.html from the committed caches.
# Offline by default. FETCH=1 allows cache misses to be fetched (public Solana RPC, CoinGecko;
# set COINGECKO_API_KEY for the Demo API).
set -euo pipefail
cd "$(dirname "$0")/.."

offline=--offline
[[ "${FETCH:-0}" == 1 ]] && offline=

# The ANSEM liquidation of 2026-11-24 09:04 UTC: 13.5% under mark, inside the spot minute.
feature=4fSCnqEgifEnmJy53deGxSrAqWHtBjZvSU1KDmQodLzeghsJGYw2SNJkdaUB14qWD4fQdFxCGrfEBGZY6fY1pPPu

cargo build --release --quiet
plq=target/release/plq
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

$plq liqs data/keeper_sigs.txt $offline > "$tmp/liqs.jsonl" 2> "$tmp/liqs.err" || { cat "$tmp/liqs.err" >&2; exit 1; }
$plq refs "$tmp/liqs.jsonl" $offline --markets-out data/markets.json > "$tmp/fills.jsonl"
$plq report "$tmp/fills.jsonl" --markets data/markets.json --out data/report.json
$plq site --report data/report.json --feature "$feature" $offline --out site/index.html
