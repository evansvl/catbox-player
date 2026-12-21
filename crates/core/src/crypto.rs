//! Snapshot encryption. Albums and files on catbox are readable by anyone with
//! the link, so nothing about the library may leave the device in the clear.
//!
//! Layout: magic (4) | version (1) | nonce (24) | XChaCha20-Poly1305 ciphertext
//! of the gzipped JSON. The header is authenticated as associated data.

use std::io::{Read, Write};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use hkdf::Hkdf;
use sha2::Sha256;

use crate::{Error, Result, Userhash};

const MAGIC: &[u8; 4] = b"CBXP";
const VERSION: u8 = 1;
const HEADER: usize = MAGIC.len() + 1;
const NONCE: usize = 24;
const MAX_PLAINTEXT: u64 = 256 * 1024 * 1024;

pub(crate) struct Cipher(XChaCha20Poly1305);

impl Cipher {
    pub fn new(userhash: &Userhash) -> Self {
        let mut key = [0u8; 32];
        Hkdf::<Sha256>::new(Some(b"catbox-player"), userhash.expose().as_bytes())
            .expand(b"library snapshot v1", &mut key)
            .expect("32 bytes is a valid HKDF output length");
        Self(XChaCha20Poly1305::new(&key.into()))
    }

    pub fn seal(&self, plaintext: &[u8]) -> Vec<u8> {
        let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
        gzip.write_all(plaintext).expect("writing to memory");
        let packed = gzip.finish().expect("writing to memory");

        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce).expect("system random generator");
        let mut out = Vec::with_capacity(HEADER + NONCE + packed.len() + 16);
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        let sealed = self
            .0
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &packed,
                    aad: &out[..HEADER],
                },
            )
            .expect("snapshot fits the cipher limit");
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        out
    }

    pub fn open(&self, data: &[u8]) -> Result<Vec<u8>> {
        if data.len() < HEADER + NONCE || &data[..MAGIC.len()] != MAGIC {
            return Err(Error::Decrypt);
        }
        if data[MAGIC.len()] != VERSION {
            return Err(Error::NewerFormat);
        }
        let nonce: [u8; NONCE] = data[HEADER..HEADER + NONCE]
            .try_into()
            .expect("length checked above");
        let packed = self
            .0
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &data[HEADER + NONCE..],
                    aad: &data[..HEADER],
                },
            )
            .map_err(|_| Error::Decrypt)?;
        let mut out = Vec::new();
        GzDecoder::new(packed.as_slice())
            .take(MAX_PLAINTEXT + 1)
            .read_to_end(&mut out)
            .map_err(|_| Error::Decrypt)?;
        if out.len() as u64 > MAX_PLAINTEXT {
            return Err(Error::Invalid("library snapshot is too large".into()));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher(hash: &str) -> Cipher {
        Cipher::new(&hash.parse().unwrap())
    }

    #[test]
    fn round_trip_and_tampering() {
        let a = cipher("098f6bcd4621d373cade4e832");
        let sealed = a.seal(b"hello");
        assert_eq!(a.open(&sealed).unwrap(), b"hello");
        assert_ne!(sealed, a.seal(b"hello"), "nonce must be fresh");

        assert!(matches!(
            cipher("198f6bcd4621d373cade4e832").open(&sealed),
            Err(Error::Decrypt)
        ));
        for i in [0, HEADER, sealed.len() - 1] {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(matches!(a.open(&bad), Err(Error::Decrypt)), "byte {i}");
        }
        assert!(a.open(b"").is_err());
        let mut newer = sealed;
        newer[4] = 2;
        assert!(matches!(a.open(&newer), Err(Error::NewerFormat)));
    }
}
