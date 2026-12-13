#!/usr/bin/env bash
# Extend the window to now: list the keeper's signatures from SINCE (default 2026-11-24 00:00
# UTC) to the newest, fetch what isn't cached, and rebuild. Read-only network access.
# Set COINGECKO_PRO_API_KEY to fetch CoinGecko data through the Pro API and replace the
# GeckoTerminal candles in the cache (REFETCH_ONCHAIN=0 keeps cached candles and fetches only
# misses); RPC to use an endpoint other than public mainnet. The listing time is recorded in
# data/keeper_sigs_listed_at.txt and shown on the page as "Data through".
set -euo pipefail
cd "$(dirname "$0")/.."

keeper=BP7sV1VFnbPMPyJX1tZNbXHbZkyLNFEaBWJhyMvkbxKz
since=${SINCE:-1795478400}

cargo build --release --quiet
listed_at=$(date -u +%s)
"${CARGO_TARGET_DIR:-target}"/release/plq sigs "$keeper" --pages 20 --since "$since" > data/keeper_sigs.txt.new
mv data/keeper_sigs.txt.new data/keeper_sigs.txt
echo "$listed_at" > data/keeper_sigs_listed_at.txt
echo "$(wc -l < data/keeper_sigs.txt) signatures since $since" >&2

if [[ -n "${COINGECKO_PRO_API_KEY:-}" && "${REFETCH_ONCHAIN:-1}" == 1 ]]; then
  REFETCH_ONCHAIN=1 ./scripts/build.sh
else
  FETCH=1 REFETCH_ONCHAIN=0 ./scripts/build.sh
fi
