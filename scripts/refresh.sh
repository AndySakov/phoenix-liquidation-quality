#!/usr/bin/env bash
# Extend the window to now: list the keeper's signatures from SINCE (default 2026-11-24 00:00
# UTC) to the newest, fetch what isn't cached, and rebuild. Read-only network access.
# Set COINGECKO_PRO_API_KEY to fetch CoinGecko data through the Pro API and replace the
# GeckoTerminal candles in the cache; RPC to use an endpoint other than public mainnet.
set -euo pipefail
cd "$(dirname "$0")/.."

keeper=BP7sV1VFnbPMPyJX1tZNbXHbZkyLNFEaBWJhyMvkbxKz
since=${SINCE:-1795478400}

cargo build --release --quiet
target/release/plq sigs "$keeper" --pages 20 --since "$since" > data/keeper_sigs.txt.new
mv data/keeper_sigs.txt.new data/keeper_sigs.txt
echo "$(wc -l < data/keeper_sigs.txt) signatures since $since" >&2

if [[ -n "${COINGECKO_PRO_API_KEY:-}" ]]; then
  REFETCH_ONCHAIN=1 ./scripts/build.sh
else
  FETCH=1 ./scripts/build.sh
fi
