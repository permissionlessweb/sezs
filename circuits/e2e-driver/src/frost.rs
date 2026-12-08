//! Real frost-ed25519 (2-of-3) for `UpdateGuestRoot`. The contract checks this
//! signature against `guest_root_vk`. Shares stay in the env; only the
//! verifying key is public.

use frost::keys::dkg;
use frost_ed25519 as frost;
use rand08::rngs::OsRng;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const DOMAIN: &[u8] = b"sezs-guest-root-v1";

pub fn guest_root_message(contract: &str, epoch: u32, leaf_count: u32, root: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(DOMAIN.len() + contract.len() + 8 + root.len());
    msg.extend_from_slice(DOMAIN);
    msg.extend_from_slice(contract.as_bytes());
    msg.extend_from_slice(&epoch.to_le_bytes());
    msg.extend_from_slice(&leaf_count.to_le_bytes());
    msg.extend_from_slice(root);
    msg
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Admin {
    pub verifying_key: [u8; 32],
    pubkey: frost::keys::PublicKeyPackage,
    keys: BTreeMap<u16, frost::keys::KeyPackage>,
}

impl Admin {
    /// Fresh 2-of-3 DKG. Every share is real; the contract will reject a bad signature.
    pub fn dkg() -> Result<Self, String> {
        let (t, n) = (2u16, 3u16);
        let mut r1_secrets = BTreeMap::new();
        let mut r1_pkgs = BTreeMap::new();
        for id in 1u16..=n {
            let ident = frost::Identifier::try_from(id).map_err(|e| e.to_string())?;
            let (secret, pkg) = dkg::part1(ident, n, t, OsRng).map_err(|e| e.to_string())?;
            r1_secrets.insert(id, secret);
            r1_pkgs.insert(id, pkg);
        }
        let mut r2_secrets = BTreeMap::new();
        let mut r2_pkgs: BTreeMap<u16, BTreeMap<frost::Identifier, _>> = BTreeMap::new();
        for id in 1u16..=n {
            let mut pkgs = BTreeMap::new();
            for (jid, pkg) in &r1_pkgs {
                if *jid != id {
                    pkgs.insert(
                        frost::Identifier::try_from(*jid).map_err(|e| e.to_string())?,
                        pkg.clone(),
                    );
                }
            }
            let (secret, out) =
                dkg::part2(r1_secrets[&id].clone(), &pkgs).map_err(|e| e.to_string())?;
            r2_secrets.insert(id, secret);
            r2_pkgs.insert(id, out);
        }
        let mut keys = BTreeMap::new();
        let mut pubkey = None;
        for id in 1u16..=n {
            let ident = frost::Identifier::try_from(id).map_err(|e| e.to_string())?;
            let mut r1 = BTreeMap::new();
            for (jid, pkg) in &r1_pkgs {
                if *jid != id {
                    r1.insert(
                        frost::Identifier::try_from(*jid).map_err(|e| e.to_string())?,
                        pkg.clone(),
                    );
                }
            }
            let mut r2 = BTreeMap::new();
            for (jid, outs) in &r2_pkgs {
                if *jid == id {
                    continue;
                }
                if let Some(pkg) = outs.get(&ident) {
                    r2.insert(
                        frost::Identifier::try_from(*jid).map_err(|e| e.to_string())?,
                        pkg.clone(),
                    );
                }
            }
            let (kp, pk) = dkg::part3(&r2_secrets[&id], &r1, &r2).map_err(|e| e.to_string())?;
            keys.insert(id, kp);
            pubkey = Some(pk);
        }
        let pubkey = pubkey.ok_or("dkg produced no verifying key")?;
        let vk_bytes = pubkey
            .verifying_key()
            .serialize()
            .map_err(|e| e.to_string())?;
        let verifying_key = <[u8; 32]>::try_from(vk_bytes.as_slice())
            .map_err(|_| format!("verifying key is {} bytes", vk_bytes.len()))?;
        Ok(Self {
            verifying_key,
            pubkey,
            keys,
        })
    }

    /// Sign with shares 1 and 2. Returns the 64-byte signature the contract deserializes.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], String> {
        let ids = [1u16, 2u16];
        let mut commitments = BTreeMap::new();
        let mut nonces = BTreeMap::new();
        for id in ids {
            let (n, c) = frost::round1::commit(self.keys[&id].signing_share(), &mut OsRng);
            commitments.insert(
                frost::Identifier::try_from(id).map_err(|e| e.to_string())?,
                c,
            );
            nonces.insert(id, n);
        }
        let pkg = frost::SigningPackage::new(commitments, message);
        let mut shares = BTreeMap::new();
        for id in ids {
            let share = frost::round2::sign(&pkg, &nonces[&id], &self.keys[&id])
                .map_err(|e| e.to_string())?;
            shares.insert(
                frost::Identifier::try_from(id).map_err(|e| e.to_string())?,
                share,
            );
        }
        let sig = frost::aggregate(&pkg, &shares, &self.pubkey).map_err(|e| e.to_string())?;
        let raw = sig.serialize().map_err(|e| e.to_string())?;
        <[u8; 64]>::try_from(raw.as_slice())
            .map_err(|_| format!("signature is {} bytes", raw.len()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let bytes = bincode::serialize(self).map_err(|e| e.to_string())?;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_verifies_under_the_dkg_key() {
        let admin = Admin::dkg().unwrap();
        let msg = guest_root_message("terp1e2econtract", 1, 4, &[0xab; 32]);
        let raw = admin.sign(&msg).unwrap();
        let vk = frost::VerifyingKey::deserialize(&admin.verifying_key).unwrap();
        let sig = frost::Signature::deserialize(&raw).unwrap();
        vk.verify(&msg, &sig).unwrap();
        let mut bad = msg.clone();
        bad[0] ^= 1;
        assert!(vk.verify(&bad, &sig).is_err());
    }
}
