//! One-time encrypted channel for connecting two computers.
//!
//! The initiator commits to its public key before it sees the other one, so somebody in the middle
//! gets a single guess at the six digits that people compare on both screens.

use anyhow::{Result, anyhow, ensure};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral};
use ring::hkdf;
use ring::rand::SystemRandom;

use crate::sync_crypto::{derive_subkey, random_nonce};

const COMMIT_CONTEXT: &str = "kopipe 2026-12 pairing commitment v1";
const TRANSCRIPT_CONTEXT: &str = "kopipe 2026-12 pairing transcript v1";

/// What one side reveals. Both values are public.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairingReveal {
    pub public: [u8; 32],
    pub salt: [u8; 32],
}

impl PairingReveal {
    pub fn commitment(&self) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new_derive_key(COMMIT_CONTEXT);
        hasher.update(&self.public).update(&self.salt);
        *hasher.finalize().as_bytes()
    }
}

pub struct PairingSecret {
    private: EphemeralPrivateKey,
    reveal: PairingReveal,
}

impl PairingSecret {
    pub fn generate() -> Result<Self> {
        let private = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new())
            .map_err(|_| anyhow!("Pairing random source unavailable"))?;
        let public = private
            .compute_public_key()
            .map_err(|_| anyhow!("Pairing key generation failed"))?;
        let reveal = PairingReveal {
            public: public.as_ref().try_into()?,
            salt: crate::key_store::generate_random_key()?,
        };
        Ok(Self { private, reveal })
    }

    pub fn reveal(&self) -> PairingReveal {
        self.reveal
    }

    /// `plan` is what the initiator asked for. Two sides that disagree about it get different codes.
    pub fn finish(self, initiator: bool, peer: PairingReveal, plan: &str) -> Result<PairingChannel> {
        let (first, second) = if initiator {
            (self.reveal, peer)
        } else {
            (peer, self.reveal)
        };
        let mut transcript = blake3::Hasher::new_derive_key(TRANSCRIPT_CONTEXT);
        for side in [first, second] {
            transcript.update(&side.public).update(&side.salt);
        }
        transcript.update(plan.as_bytes());
        let salt = transcript.finalize();
        agree_ephemeral(
            self.private,
            &UnparsedPublicKey::new(&X25519, peer.public),
            |shared| {
                let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt.as_bytes()).extract(shared);
                let code = derive_subkey(&prk, b"code")?;
                let number = u64::from_be_bytes(code[..8].try_into()?) % 1_000_000;
                let to_second = aead_key(&derive_subkey(&prk, b"initiator to responder")?)?;
                let to_first = aead_key(&derive_subkey(&prk, b"responder to initiator")?)?;
                let (send, receive) = if initiator {
                    (to_second, to_first)
                } else {
                    (to_first, to_second)
                };
                Ok(PairingChannel { code: format!("{number:06}"), send, receive })
            },
        )
        .map_err(|_| anyhow!("Pairing key agreement failed"))?
    }
}

fn aead_key(bytes: &[u8; 32]) -> Result<LessSafeKey> {
    Ok(LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, bytes).map_err(|_| anyhow!("Pairing cipher init failed"))?,
    ))
}

pub struct PairingChannel {
    code: String,
    send: LessSafeKey,
    receive: LessSafeKey,
}

impl PairingChannel {
    /// Six digits that match on both computers unless somebody sits between them.
    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let nonce = random_nonce()?;
        let mut sealed = plaintext.to_vec();
        self.send
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut sealed)
            .map_err(|_| anyhow!("Pairing encryption failed"))?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    pub fn open(&self, sealed: &[u8]) -> Result<Vec<u8>> {
        ensure!(sealed.len() > 12, "Pairing message is too short");
        let (nonce, body) = sealed.split_at(12);
        let mut body = body.to_vec();
        let plain = self
            .receive
            .open_in_place(Nonce::assume_unique_for_key(nonce.try_into()?), Aad::empty(), &mut body)
            .map_err(|_| anyhow!("Pairing message failed authentication"))?;
        Ok(plain.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connect(plan_a: &str, plan_b: &str) -> Result<(PairingChannel, PairingChannel)> {
        let (a, b) = (PairingSecret::generate()?, PairingSecret::generate()?);
        let (ra, rb) = (a.reveal(), b.reveal());
        Ok((a.finish(true, rb, plan_a)?, b.finish(false, ra, plan_b)?))
    }

    #[test]
    fn both_sides_share_a_code_and_a_two_way_channel() -> Result<()> {
        let (a, b) = connect("peer_hub", "peer_hub")?;
        assert_eq!(a.code(), b.code());
        assert_eq!(a.code().len(), 6);
        assert_eq!(b.open(&a.seal(b"to b")?)?, b"to b");
        assert_eq!(a.open(&b.seal(b"to a")?)?, b"to a");
        // A message cannot be reflected to its sender, or changed.
        let mut sealed = a.seal(b"to b")?;
        assert!(a.open(&sealed).is_err());
        sealed[14] ^= 1;
        assert!(b.open(&sealed).is_err());
        assert!(b.open(b"short").is_err());
        Ok(())
    }

    #[test]
    fn a_changed_plan_or_a_machine_in_the_middle_breaks_the_channel() -> Result<()> {
        let (a, b) = connect("peer_client", "peer_hub")?;
        assert!(b.open(&a.seal(b"key")?).is_err());

        let (a, m1) = connect("join", "join")?;
        let (m2, b) = connect("join", "join")?;
        assert!(b.open(&a.seal(b"key")?).is_err());
        assert!(m1.open(&a.seal(b"key")?).is_ok() && m2.code() == b.code());
        Ok(())
    }

    #[test]
    fn a_commitment_fixes_the_key_and_a_weak_key_is_refused() -> Result<()> {
        let secret = PairingSecret::generate()?;
        let mut other = secret.reveal();
        other.salt[0] ^= 1;
        assert_ne!(secret.reveal().commitment(), other.commitment());
        let zero = PairingReveal { public: [0; 32], salt: [0; 32] };
        assert!(secret.finish(true, zero, "join").is_err());
        Ok(())
    }
}
