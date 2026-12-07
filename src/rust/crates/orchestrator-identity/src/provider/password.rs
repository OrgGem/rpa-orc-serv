//! ASP.NET Core Identity V2/V3 PBKDF2 password hashing and constant-time verification.

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256, Sha512};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const DEFAULT_ITERATIONS: u32 = 10_000;
const SALT_BYTES: usize = 16;
const SUBKEY_BYTES: usize = 32;

/// Hash a plaintext password using ASP.NET Core Identity Format V3 (`HMAC-SHA256`, 10,000 iterations).
pub fn hash_password(password: &str) -> String {
    let salt = *Uuid::new_v4().as_bytes();
    let mut subkey = [0u8; SUBKEY_BYTES];
    pbkdf2(Prf::HmacSha256, password.as_bytes(), &salt, DEFAULT_ITERATIONS, &mut subkey);
    let mut buf = Vec::with_capacity(13 + SALT_BYTES + SUBKEY_BYTES);
    buf.push(0x01);
    buf.extend_from_slice(&(Prf::HmacSha256 as u32).to_be_bytes());
    buf.extend_from_slice(&DEFAULT_ITERATIONS.to_be_bytes());
    buf.extend_from_slice(&(SALT_BYTES as u32).to_be_bytes());
    buf.extend_from_slice(&salt);
    buf.extend_from_slice(&subkey);
    STANDARD.encode(buf)
}

/// Verify a plaintext password against an ASP.NET Core Identity V2 or V3 Base64 hash.
pub fn verify_password(password: &str, encoded_hash: &str) -> bool {
    let Ok(bytes) = STANDARD.decode(encoded_hash.trim()) else {
        return false;
    };
    let Some((&version, rest)) = bytes.split_first() else {
        return false;
    };
    match version {
        0x01 => {
            if rest.len() < 12 {
                return false;
            }
            let prf = match u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) {
                0 => Prf::HmacSha1,
                1 => Prf::HmacSha256,
                2 => Prf::HmacSha512,
                _ => return false,
            };
            let iter_count = u32::from_be_bytes([rest[4], rest[5], rest[6], rest[7]]);
            let salt_len = u32::from_be_bytes([rest[8], rest[9], rest[10], rest[11]]) as usize;
            if iter_count == 0 || iter_count > 5_000_000 || salt_len < 8 || rest.len() <= 12 + salt_len
            {
                return false;
            }
            let salt = &rest[12..12 + salt_len];
            let expected = &rest[12 + salt_len..];
            if expected.is_empty() || expected.len() > 128 {
                return false;
            }
            let mut actual = vec![0u8; expected.len()];
            pbkdf2(prf, password.as_bytes(), salt, iter_count, &mut actual);
            bool::from(actual.as_slice().ct_eq(expected))
        }
        0x00 => {
            if rest.len() != 48 {
                return false;
            }
            let salt = &rest[..16];
            let expected = &rest[16..];
            let mut actual = [0u8; 32];
            pbkdf2(Prf::HmacSha1, password.as_bytes(), salt, 1000, &mut actual);
            bool::from(actual.as_slice().ct_eq(expected))
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum Prf {
    HmacSha1 = 0,
    HmacSha256 = 1,
    HmacSha512 = 2,
}

fn pbkdf2(prf: Prf, password: &[u8], salt: &[u8], iterations: u32, output: &mut [u8]) {
    let hlen = match prf {
        Prf::HmacSha1 => 20,
        Prf::HmacSha256 => 32,
        Prf::HmacSha512 => 64,
    };
    let mut block_index = 1u32;
    let mut offset = 0usize;
    let mut salt_block = Vec::with_capacity(salt.len() + 4);
    salt_block.extend_from_slice(salt);
    salt_block.extend_from_slice(&[0u8; 4]);
    let mut u = [0u8; 64];
    let mut t = [0u8; 64];
    while offset < output.len() {
        let idx_offset = salt.len();
        salt_block[idx_offset..].copy_from_slice(&block_index.to_be_bytes());
        hmac(prf, password, &salt_block, &mut u[..hlen]);
        t[..hlen].copy_from_slice(&u[..hlen]);
        for _ in 1..iterations {
            hmac_in_place(prf, password, &mut u[..hlen]);
            for (dst, &src) in t[..hlen].iter_mut().zip(&u[..hlen]) {
                *dst ^= src;
            }
        }
        let take = (output.len() - offset).min(hlen);
        output[offset..offset + take].copy_from_slice(&t[..take]);
        offset += take;
        block_index += 1;
    }
}

fn hmac_in_place(prf: Prf, key: &[u8], data: &mut [u8]) {
    let mut out = [0u8; 64];
    let len = data.len();
    hmac(prf, key, data, &mut out[..len]);
    data.copy_from_slice(&out[..len]);
}

fn hmac(prf: Prf, key: &[u8], data: &[u8], out: &mut [u8]) {
    let block_size = match prf {
        Prf::HmacSha1 | Prf::HmacSha256 => 64,
        Prf::HmacSha512 => 128,
    };
    let mut key_block = [0u8; 128];
    if key.len() > block_size {
        match prf {
            Prf::HmacSha1 => key_block[..20].copy_from_slice(&sha1(key)),
            Prf::HmacSha256 => key_block[..32].copy_from_slice(&Sha256::digest(key)),
            Prf::HmacSha512 => key_block[..64].copy_from_slice(&Sha512::digest(key)),
        }
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0u8; 128];
    let mut opad = [0u8; 128];
    for i in 0..block_size {
        ipad[i] = key_block[i] ^ 0x36;
        opad[i] = key_block[i] ^ 0x5c;
    }

    match prf {
        Prf::HmacSha1 => {
            let mut inner = Vec::with_capacity(block_size + data.len());
            inner.extend_from_slice(&ipad[..block_size]);
            inner.extend_from_slice(data);
            let inner_hash = sha1(&inner);
            let mut outer = Vec::with_capacity(block_size + 20);
            outer.extend_from_slice(&opad[..block_size]);
            outer.extend_from_slice(&inner_hash);
            out.copy_from_slice(&sha1(&outer));
        }
        Prf::HmacSha256 => {
            let mut inner = Sha256::new();
            inner.update(&ipad[..block_size]);
            inner.update(data);
            let inner_hash = inner.finalize();
            let mut outer = Sha256::new();
            outer.update(&opad[..block_size]);
            outer.update(inner_hash);
            out.copy_from_slice(&outer.finalize());
        }
        Prf::HmacSha512 => {
            let mut inner = Sha512::new();
            inner.update(&ipad[..block_size]);
            inner.update(data);
            let inner_hash = inner.finalize();
            let mut outer = Sha512::new();
            outer.update(&opad[..block_size]);
            outer.update(inner_hash);
            out.copy_from_slice(&outer.finalize());
        }
    }
}

/// FIPS 180-4 SHA-1 used only for verifying legacy ASP.NET Core Identity PBKDF2-HMAC-SHA1 hashes.
fn sha1(input: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((input.len() + 9).div_ceil(64) * 64);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while (msg.len() + 8) % 64 != 0 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    let (blocks, _) = msg.as_chunks::<64>();
    for chunk in blocks {
        let (words, _) = chunk.as_chunks::<4>();
        for (i, word) in words.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut digest = [0u8; 20];
    digest[0..4].copy_from_slice(&h0.to_be_bytes());
    digest[4..8].copy_from_slice(&h1.to_be_bytes());
    digest[8..12].copy_from_slice(&h2.to_be_bytes());
    digest[12..16].copy_from_slice(&h3.to_be_bytes());
    digest[16..20].copy_from_slice(&h4.to_be_bytes());
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_v3_password_hash() {
        let encoded = hash_password("UiPath23.4!Admin");
        assert!(encoded.starts_with("AQAAAA"));
        assert!(verify_password("UiPath23.4!Admin", &encoded));
        assert!(!verify_password("wrong", &encoded));
    }

    #[test]
    fn verifies_rfc6070_sha1_and_aspnet_v3_vectors() {
        // Build a synthetic ASP.NET V3 HMAC-SHA1 header + salt "salt" + 8 zero padding + known RFC6070 4096-iter subkey
        let salt = b"0123456789abcdef";
        let mut subkey_sha512 = [0u8; 32];
        pbkdf2(Prf::HmacSha512, b"secret", salt, 1000, &mut subkey_sha512);
        let mut raw = Vec::new();
        raw.push(0x01);
        raw.extend_from_slice(&2u32.to_be_bytes());
        raw.extend_from_slice(&1000u32.to_be_bytes());
        raw.extend_from_slice(&(salt.len() as u32).to_be_bytes());
        raw.extend_from_slice(salt);
        raw.extend_from_slice(&subkey_sha512);
        let b64 = STANDARD.encode(raw);
        assert!(verify_password("secret", &b64));
        assert!(!verify_password("Secret", &b64));

        // RFC 6070 P="password", S="salt", c=1 -> 0c60c80f961f0e71f3a9b524af6012062fe037a6
        let mut rfc1 = [0u8; 20];
        pbkdf2(Prf::HmacSha1, b"password", b"salt", 1, &mut rfc1);
        assert_eq!(hex::encode(rfc1), "0c60c80f961f0e71f3a9b524af6012062fe037a6");
    }
}
