#!/usr/bin/env bash
# Rebuild data/report.json and site/index.html from the committed caches.
# Offline by default. FETCH=1 allows cache misses to be fetched (public Solana RPC, CoinGecko;
# set COINGECKO_PRO_API_KEY for a paid key such as the hackathon Analyst plan, or
# COINGECKO_API_KEY for a Demo key). REFETCH_ONCHAIN=1 (implies FETCH=1) fetches token pools and
# pool candles again through the key's API, replacing the cached GeckoTerminal responses.
set -euo pipefail
cd "$(dirname "$0")/.."

offline=--offline
refetch=
[[ "${FETCH:-0}" == 1 ]] && offline=
[[ "${REFETCH_ONCHAIN:-0}" == 1 ]] && offline= && refetch=--refetch-onchain

# The ANSEM liquidation of 2026-11-24 09:04 UTC: 13.5% under mark, inside the spot minute.
feature=4fSCnqEgifEnmJy53deGxSrAqWHtBjZvSU1KDmQodLzeghsJGYw2SNJkdaUB14qWD4fQdFxCGrfEBGZY6fY1pPPu

cargo build --release --quiet
plq=${CARGO_TARGET_DIR:-target}/release/plq
through=()
[[ -f data/keeper_sigs_listed_at.txt ]] && through=(--through "$(< data/keeper_sigs_listed_at.txt)")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

$plq liqs data/keeper_sigs.txt $offline > "$tmp/liqs.jsonl" 2> "$tmp/liqs.err" || { cat "$tmp/liqs.err" >&2; exit 1; }
$plq refs "$tmp/liqs.jsonl" $offline $refetch --markets-out data/markets.json > "$tmp/fills.jsonl"
$plq report "$tmp/fills.jsonl" --markets data/markets.json --out data/report.json
$plq site --report data/report.json --feature "$feature" ${through[@]+"${through[@]}"} $offline $refetch --out site/index.html
