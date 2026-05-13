//! Simple GF(256) Shamir secret sharing for Shamir shard recombination.
//!
//! Per ADR 0006, master-key shards are combined as follows:
//!
//!   * **k = 2, n = 3** — server shard, device shard, social-recovery
//!     shard. Any two reconstruct the secret.
//!
//! Implementation notes:
//!
//!   * Operates over GF(2⁸), same field as AES. Each byte of the secret
//!     is split independently, which is standard for binary secrets.
//!   * Uses a seeded PRNG passed in by the caller so tests are
//!     deterministic and the production caller can feed a secure RNG.
//!   * The secret is never reconstructed server-side. This code runs on
//!     the client during recovery — shipped here because the Rust core
//!     is the canonical implementation and the Flutter side FFIs it.
//!
//! Not a security audit substitute: threshold_secret_sharing has a
//! reputable crate; we ship our own to avoid a heavy dep for the v1
//! shape. For M7+ we swap to a reviewed crate behind the same API.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// All shards are the secret length + 1 byte for the x-coordinate.
/// Secret length is pinned to 32 bytes (AES-256 key / XChaCha20 key).
pub const SHARD_BYTES: usize = 32 + 1;
pub const SECRET_BYTES: usize = 32;

#[derive(Debug, Error)]
pub enum ShamirError {
    #[error("shamir: wrong secret length: {0}, expected {}", SECRET_BYTES)]
    WrongSecretLen(usize),
    #[error("shamir: wrong shard length: {0}, expected {}", SHARD_BYTES)]
    WrongShardLen(usize),
    #[error("shamir: need at least {threshold} shards, got {got}")]
    NotEnoughShards { threshold: usize, got: usize },
    #[error("shamir: duplicate shard x-coordinate {0}")]
    DuplicateX(u8),
    #[error("shamir: x-coordinate must be non-zero")]
    ZeroX,
    #[error("shamir: threshold must be ≥ 2 and ≤ shares")]
    InvalidThreshold,
}

/// A single share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shard {
    /// The x-coordinate this shard was evaluated at. Non-zero.
    pub x: u8,
    /// The y-coordinate bytes. `SECRET_BYTES` long.
    pub y: Vec<u8>,
}

/// Split `secret` into `n` shards, threshold `k`. Uses `rand_byte` as
/// the source of randomness (typically `rand::thread_rng`).
pub fn split(
    secret: &[u8; SECRET_BYTES],
    k: usize,
    n: usize,
    mut rand_byte: impl FnMut() -> u8,
) -> Result<Vec<Shard>, ShamirError> {
    if k < 2 || k > n {
        return Err(ShamirError::InvalidThreshold);
    }
    // Per-byte Shamir: build k-1 random coefficients, secret is the
    // constant term.
    let mut shards: Vec<Shard> = (1..=n as u8)
        .map(|x| Shard {
            x,
            y: Vec::with_capacity(SECRET_BYTES),
        })
        .collect();

    for byte_idx in 0..SECRET_BYTES {
        let mut coeffs = vec![secret[byte_idx]];
        for _ in 1..k {
            coeffs.push(rand_byte());
        }
        for shard in &mut shards {
            let mut acc = 0u8;
            let mut x_pow = 1u8;
            for c in &coeffs {
                acc = gf_add(acc, gf_mul(*c, x_pow));
                x_pow = gf_mul(x_pow, shard.x);
            }
            shard.y.push(acc);
        }
    }
    Ok(shards)
}

/// Reconstruct the secret from any `k` shards.
pub fn recombine(shards: &[Shard]) -> Result<[u8; SECRET_BYTES], ShamirError> {
    if shards.len() < 2 {
        return Err(ShamirError::NotEnoughShards {
            threshold: 2,
            got: shards.len(),
        });
    }
    // Enforce shard shape.
    for s in shards {
        if s.y.len() != SECRET_BYTES {
            return Err(ShamirError::WrongShardLen(s.y.len() + 1));
        }
        if s.x == 0 {
            return Err(ShamirError::ZeroX);
        }
    }
    // Duplicate-x detection.
    for i in 0..shards.len() {
        for j in (i + 1)..shards.len() {
            if shards[i].x == shards[j].x {
                return Err(ShamirError::DuplicateX(shards[i].x));
            }
        }
    }

    let mut out = [0u8; SECRET_BYTES];
    for byte_idx in 0..SECRET_BYTES {
        // Lagrange interpolation at x = 0.
        let mut total = 0u8;
        for (i, s_i) in shards.iter().enumerate() {
            let mut num = 1u8;
            let mut den = 1u8;
            for (j, s_j) in shards.iter().enumerate() {
                if i == j {
                    continue;
                }
                num = gf_mul(num, s_j.x); // (0 - x_j) * -1 cancels; in GF(2^8) -x = x.
                den = gf_mul(den, gf_sub(s_i.x, s_j.x));
            }
            let li = gf_div(num, den);
            let contrib = gf_mul(s_i.y[byte_idx], li);
            total = gf_add(total, contrib);
        }
        out[byte_idx] = total;
    }
    Ok(out)
}

// --- GF(2^8) arithmetic, Rijndael poly 0x11b --------------------------

fn gf_add(a: u8, b: u8) -> u8 {
    a ^ b
}
fn gf_sub(a: u8, b: u8) -> u8 {
    a ^ b
}

fn gf_mul(a: u8, b: u8) -> u8 {
    let mut p = 0u8;
    let mut a = a;
    let mut b = b;
    for _ in 0..8 {
        if b & 1 != 0 {
            p ^= a;
        }
        let hi_bit = a & 0x80;
        a <<= 1;
        if hi_bit != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    p
}

fn gf_div(a: u8, b: u8) -> u8 {
    // Division in GF(2^8): a / b = a * b^(-1). Compute inverse via
    // Fermat's little: b^(254).
    let inv = gf_pow(b, 254);
    gf_mul(a, inv)
}

fn gf_pow(mut base: u8, mut exp: u32) -> u8 {
    let mut acc = 1u8;
    while exp > 0 {
        if exp & 1 == 1 {
            acc = gf_mul(acc, base);
        }
        base = gf_mul(base, base);
        exp >>= 1;
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn det_rand() -> impl FnMut() -> u8 {
        let mut s: u64 = 0x0123_4567_89ab_cdef;
        move || {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (s >> 56) as u8
        }
    }

    #[test]
    fn split_and_recombine_roundtrips() {
        let secret: [u8; 32] = {
            let mut s = [0u8; 32];
            for (i, v) in s.iter_mut().enumerate() {
                *v = i as u8;
            }
            s
        };
        let shards = split(&secret, 2, 3, det_rand()).unwrap();
        assert_eq!(shards.len(), 3);

        // Any 2-of-3 combination recovers the secret.
        for i in 0..shards.len() {
            for j in (i + 1)..shards.len() {
                let got = recombine(&[shards[i].clone(), shards[j].clone()]).unwrap();
                assert_eq!(got, secret);
            }
        }
    }

    #[test]
    fn recombine_rejects_duplicate_x() {
        let s1 = Shard {
            x: 1,
            y: vec![0u8; 32],
        };
        let s2 = Shard {
            x: 1,
            y: vec![1u8; 32],
        };
        let err = recombine(&[s1, s2]).unwrap_err();
        assert!(matches!(err, ShamirError::DuplicateX(1)));
    }

    #[test]
    fn recombine_rejects_zero_x() {
        let s1 = Shard {
            x: 0,
            y: vec![0u8; 32],
        };
        let s2 = Shard {
            x: 2,
            y: vec![1u8; 32],
        };
        let err = recombine(&[s1, s2]).unwrap_err();
        assert!(matches!(err, ShamirError::ZeroX));
    }

    #[test]
    fn recombine_rejects_short_shards() {
        let s1 = Shard {
            x: 1,
            y: vec![0u8; 4],
        };
        let s2 = Shard {
            x: 2,
            y: vec![1u8; 4],
        };
        let err = recombine(&[s1, s2]).unwrap_err();
        assert!(matches!(err, ShamirError::WrongShardLen(_)));
    }

    #[test]
    fn split_requires_threshold_gte_two() {
        let secret = [0u8; 32];
        let err = split(&secret, 1, 3, det_rand()).unwrap_err();
        assert!(matches!(err, ShamirError::InvalidThreshold));
    }

    #[test]
    fn single_shard_cannot_recover() {
        let secret = [7u8; 32];
        let shards = split(&secret, 2, 3, det_rand()).unwrap();
        let err = recombine(&[shards[0].clone()]).unwrap_err();
        assert!(matches!(err, ShamirError::NotEnoughShards { .. }));
    }
}
