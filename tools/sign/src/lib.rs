//! Signs Soroban authorization entries for a Sluice Account, or any contract
//! account whose signature is a list of `{ public_key, signature }` ed25519
//! signatures.
//!
//! The Stellar CLI signs authorizations only for its own keys, not for a
//! contract account, so the testnet scripts do it in four steps: build the
//! call, simulate it (which records the authorization entries), sign the
//! account's entries with this tool, then simulate again so the fees cover
//! the account's signature check.

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use std::fmt;
use std::str::FromStr;
use stellar_xdr::{
    Hash, HashIdPreimage, HashIdPreimageSorobanAuthorization, Limits, ReadXdr, ScAddress, ScBytes,
    ScMap, ScMapEntry, ScSymbol, ScVal, ScVec, SorobanAuthorizationEntry, SorobanCredentials,
    TransactionEnvelope, WriteXdr,
};

pub const TESTNET_PASSPHRASE: &str = "Test SDF Network ; September 2015";

#[derive(Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn err(context: &str) -> impl Fn(stellar_xdr::Error) -> Error + '_ {
    move |e| Error(format!("{context}: {e}"))
}

/// The network ID: SHA-256 of the network passphrase.
pub fn network_id(passphrase: &str) -> [u8; 32] {
    Sha256::digest(passphrase.as_bytes()).into()
}

/// The ed25519 key behind a Stellar secret seed (`S...`).
pub fn signing_key(secret: &str) -> Result<SigningKey, Error> {
    let seed = stellar_strkey::ed25519::PrivateKey::from_string(secret.trim())
        .map_err(|_| Error("not a Stellar secret seed (S...)".into()))?;
    Ok(SigningKey::from_bytes(&seed.0))
}

/// The raw ed25519 public key of a Stellar account (`G...`), as hex: the
/// form the account contract takes for its signers.
pub fn public_key_hex(account: &str) -> Result<String, Error> {
    let key = stellar_strkey::ed25519::PublicKey::from_string(account.trim())
        .map_err(|_| Error("not a Stellar account address (G...)".into()))?;
    Ok(hex::encode(key.0))
}

/// The 32-byte payload the account's `__check_auth` verifies for `entry`.
pub fn payload(
    entry: &SorobanAuthorizationEntry,
    network_id: &[u8; 32],
    valid_until: u32,
) -> Result<[u8; 32], Error> {
    let SorobanCredentials::Address(credentials) = &entry.credentials else {
        return Err(Error(
            "entry is signed by the transaction source, not an address".into(),
        ));
    };
    let preimage = HashIdPreimage::SorobanAuthorization(HashIdPreimageSorobanAuthorization {
        network_id: Hash(*network_id),
        nonce: credentials.nonce,
        signature_expiration_ledger: valid_until,
        invocation: entry.root_invocation.clone(),
    });
    let bytes = preimage
        .to_xdr(Limits::none())
        .map_err(err("encode payload"))?;
    Ok(Sha256::digest(bytes).into())
}

/// One `{ public_key, signature }` value. A contract struct is a map with
/// symbol keys in sorted order.
fn signature_value(public_key: &[u8; 32], signature: &[u8; 64]) -> Result<ScVal, Error> {
    let field = |name: &str, bytes: &[u8]| -> Result<ScMapEntry, Error> {
        Ok(ScMapEntry {
            key: ScVal::Symbol(ScSymbol(name.try_into().map_err(err("symbol"))?)),
            val: ScVal::Bytes(ScBytes(bytes.to_vec().try_into().map_err(err("bytes"))?)),
        })
    };
    let fields = vec![
        field("public_key", public_key)?,
        field("signature", signature)?,
    ];
    Ok(ScVal::Map(Some(ScMap(
        fields.try_into().map_err(err("map"))?,
    ))))
}

/// Signs `entry` with every key in `keys`, valid until ledger `valid_until`.
pub fn sign_entry(
    entry: &mut SorobanAuthorizationEntry,
    network_id: &[u8; 32],
    keys: &[SigningKey],
    valid_until: u32,
) -> Result<(), Error> {
    if keys.is_empty() {
        return Err(Error("no signing keys".into()));
    }
    let hash = payload(entry, network_id, valid_until)?;
    let mut signatures = Vec::new();
    for key in keys {
        let signature = key.sign(&hash);
        signatures.push(signature_value(
            &key.verifying_key().to_bytes(),
            &signature.to_bytes(),
        )?);
    }
    if let SorobanCredentials::Address(credentials) = &mut entry.credentials {
        credentials.signature_expiration_ledger = valid_until;
        credentials.signature = ScVal::Vec(Some(ScVec(
            signatures.try_into().map_err(err("signatures"))?,
        )));
    }
    Ok(())
}

/// Signs every authorization entry of `account` (a `C...` address) in a
/// base64 transaction envelope, and returns the new envelope.
pub fn sign_transaction(
    envelope: &str,
    account: &str,
    network_id: &[u8; 32],
    keys: &[SigningKey],
    valid_until: u32,
) -> Result<String, Error> {
    let account = ScAddress::from_str(account.trim())
        .map_err(|_| Error("not a contract address (C...)".into()))?;
    let mut tx = TransactionEnvelope::from_xdr_base64(envelope.trim(), Limits::none())
        .map_err(err("read transaction"))?;
    let mut signed = 0;
    for entry in tx.auths_mut() {
        let ours = matches!(
            &entry.credentials,
            SorobanCredentials::Address(c) if c.address == account
        );
        if ours {
            sign_entry(entry, network_id, keys, valid_until)?;
            signed += 1;
        }
    }
    if signed == 0 {
        return Err(Error(
            "the transaction has no authorization entry for this account (simulate it first)"
                .into(),
        ));
    }
    tx.to_xdr_base64(Limits::none())
        .map_err(err("write transaction"))
}

#[cfg(test)]
mod test {
    use super::*;
    use ed25519_dalek::{Signature, Verifier};
    use stellar_xdr::{
        ContractId, InvokeContractArgs, SorobanAddressCredentials, SorobanAuthorizedFunction,
        SorobanAuthorizedInvocation,
    };

    fn entry() -> SorobanAuthorizationEntry {
        SorobanAuthorizationEntry {
            credentials: SorobanCredentials::Address(SorobanAddressCredentials {
                address: ScAddress::Contract(ContractId(Hash([9; 32]))),
                nonce: 42,
                signature_expiration_ledger: 0,
                signature: ScVal::Void,
            }),
            root_invocation: SorobanAuthorizedInvocation {
                function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                    contract_address: ScAddress::Contract(ContractId(Hash([8; 32]))),
                    function_name: "transfer".try_into().unwrap(),
                    args: vec![ScVal::I32(1)].try_into().unwrap(),
                }),
                sub_invocations: vec![].try_into().unwrap(),
            },
        }
    }

    #[test]
    fn signature_verifies_against_the_payload() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let id = network_id(TESTNET_PASSPHRASE);
        let mut e = entry();
        sign_entry(&mut e, &id, std::slice::from_ref(&key), 500).unwrap();
        let hash = payload(&e, &id, 500).unwrap();
        let SorobanCredentials::Address(c) = &e.credentials else {
            panic!()
        };
        assert_eq!(c.signature_expiration_ledger, 500);
        let ScVal::Vec(Some(sigs)) = &c.signature else {
            panic!()
        };
        assert_eq!(sigs.len(), 1);
        let ScVal::Map(Some(map)) = &sigs[0] else {
            panic!()
        };
        let ScVal::Bytes(sig) = &map[1].val else {
            panic!()
        };
        let sig = Signature::from_slice(sig.as_slice()).unwrap();
        key.verifying_key().verify(&hash, &sig).unwrap();
    }

    #[test]
    fn payload_depends_on_network_and_expiry() {
        let e = entry();
        let testnet = network_id(TESTNET_PASSPHRASE);
        let other = network_id("Public Global Stellar Network ; September 2015");
        assert_ne!(
            payload(&e, &testnet, 1).unwrap(),
            payload(&e, &other, 1).unwrap()
        );
        assert_ne!(
            payload(&e, &testnet, 1).unwrap(),
            payload(&e, &testnet, 2).unwrap()
        );
    }

    #[test]
    fn decodes_stellar_keys() {
        // The all-zero key, in both encodings.
        assert_eq!(
            public_key_hex("GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF").unwrap(),
            "0".repeat(64)
        );
        assert!(public_key_hex("not a key").is_err());
        assert!(signing_key("GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF").is_err());
    }
}
