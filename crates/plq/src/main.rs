use std::{
    fs,
    io::{self, BufWriter, Write},
    path::PathBuf,
    thread::sleep,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use plq::{
    decode,
    rpc::{Rpc, TxCache},
};

/// Phoenix liquidation quality. All network access is read-only; set `RPC` to use an
/// endpoint other than public mainnet.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print every Phoenix event in one transaction.
    Decode {
        sig: String,
        #[arg(long, default_value = "data/tx")]
        cache: PathBuf,
    },
    /// Print successful signatures for an address, newest first, one per line.
    Sigs {
        address: String,
        /// Pages of up to 1,000 signatures each.
        #[arg(long, default_value_t = 1)]
        pages: usize,
        /// Start below this signature.
        #[arg(long)]
        before: Option<String>,
    },
    /// Decode the liquidations in each listed transaction as JSON lines on stdout.
    Liqs {
        /// File with one signature per line.
        sigs: PathBuf,
        #[arg(long, default_value = "data/tx")]
        cache: PathBuf,
        /// Fail on a cache miss instead of fetching.
        #[arg(long)]
        offline: bool,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Decode { sig, cache } => {
            let tx = TxCache::new(cache).get_or_fetch(&Rpc::from_env(), &sig)?;
            println!("slot {} block_time {:?}", tx.slot, tx.block_time);
            for ev in decode::events(&tx)? {
                println!("{ev:?}");
            }
        }
        Cmd::Sigs {
            address,
            pages,
            before,
        } => {
            let rpc = Rpc::from_env();
            let mut out = BufWriter::new(io::stdout().lock());
            let mut before = before;
            for _ in 0..pages {
                let page = rpc.signatures(&address, before.as_deref())?;
                let Some(last) = page.last() else { break };
                before = Some(last.signature.clone());
                for s in page.iter().filter(|s| s.err.is_none()) {
                    writeln!(out, "{}", s.signature)?;
                }
                out.flush()?;
            }
        }
        Cmd::Liqs {
            sigs,
            cache,
            offline,
        } => {
            let list =
                fs::read_to_string(&sigs).with_context(|| format!("read {}", sigs.display()))?;
            let cache = TxCache::new(cache);
            let rpc = Rpc::from_env();
            let mut out = BufWriter::new(io::stdout().lock());
            let mut failed = 0usize;
            for sig in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let tx = match cache.get(sig)? {
                    Some(tx) => tx,
                    None if offline => bail!("{sig} is not cached and --offline is set"),
                    None => {
                        let tx = cache.get_or_fetch(&rpc, sig)?;
                        sleep(Duration::from_millis(400));
                        tx
                    }
                };
                match decode::liquidations(sig, &tx) {
                    Ok(rows) if rows.is_empty() => eprintln!("{sig}: no liquidation"),
                    Ok(rows) => {
                        for r in rows {
                            serde_json::to_writer(&mut out, &r)?;
                            writeln!(out)?;
                        }
                    }
                    Err(e) => {
                        failed += 1;
                        eprintln!("{e:#}");
                    }
                }
            }
            out.flush()?;
            if failed > 0 {
                bail!("{failed} transactions failed to decode");
            }
        }
    }
    Ok(())
}
