//! `sluice-sign`: signs a Sluice Account's authorization entries.
//!
//! ```text
//! sluice-sign tx --account C... --valid-until LEDGER [--network-passphrase P] < tx.xdr
//!     Signs every authorization entry of the account in the base64
//!     transaction envelope on stdin; prints the new envelope. The secret
//!     seeds (S...) come from SLUICE_SIGNING_KEYS, comma-separated, so they
//!     never appear in the process list.
//! sluice-sign pubkey G...
//!     Prints the account's raw ed25519 public key as hex.
//! ```

use std::io::Read;
use std::process::ExitCode;

use sluice_sign::{
    network_id, public_key_hex, sign_transaction, signing_key, Error, TESTNET_PASSPHRASE,
};

const USAGE: &str =
    "usage: sluice-sign tx --account C... --valid-until LEDGER [--network-passphrase P] < tx.xdr
       sluice-sign pubkey G...
Keys for `tx` come from SLUICE_SIGNING_KEYS (secret seeds, comma-separated).";

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn run(args: &[String]) -> Result<String, Error> {
    let usage = || Error(USAGE.into());
    match args.first().map(String::as_str) {
        Some("pubkey") => public_key_hex(args.get(1).ok_or_else(usage)?),
        Some("tx") => {
            let account = flag(args, "--account").ok_or_else(usage)?;
            let valid_until: u32 = flag(args, "--valid-until")
                .ok_or_else(usage)?
                .parse()
                .map_err(|_| Error("--valid-until must be a ledger number".into()))?;
            let passphrase = flag(args, "--network-passphrase").unwrap_or(TESTNET_PASSPHRASE);
            let secrets = std::env::var("SLUICE_SIGNING_KEYS").map_err(|_| {
                Error("set SLUICE_SIGNING_KEYS to the signers' secret seeds".into())
            })?;
            let keys = secrets
                .split(',')
                .filter(|s| !s.trim().is_empty())
                .map(signing_key)
                .collect::<Result<Vec<_>, _>>()?;
            let mut envelope = String::new();
            std::io::stdin()
                .read_to_string(&mut envelope)
                .map_err(|e| Error(format!("read stdin: {e}")))?;
            sign_transaction(
                &envelope,
                account,
                &network_id(passphrase),
                &keys,
                valid_until,
            )
        }
        _ => Err(usage()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("sluice-sign: {e}");
            ExitCode::FAILURE
        }
    }
}
