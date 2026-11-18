//! SHA-256 and the checking of signatures, both done by Windows.
//!
//! corelane brings no cryptography of its own. What Windows provides is
//! the code its own updates are checked with.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    NTSTATUS, STATUS_INVALID_PARAMETER, STATUS_INVALID_SIGNATURE, STATUS_SUCCESS,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PUBLIC_P256_MAGIC,
    BCRYPT_HASH_HANDLE, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash,
    BCryptDestroyHash, BCryptDestroyKey, BCryptFinishHash, BCryptHashData, BCryptImportKeyPair,
    BCryptVerifySignature,
};

use super::{PublicKey, SIGNATURE_BYTES};

/// How many bytes a SHA-256 is.
const DIGEST_BYTES: usize = 32;

/// How many bytes one coordinate of a point on P-256 is.
const COORDINATE_BYTES: u32 = 32;

/// The most that is handed to Windows in one call, which counts in 32
/// bits.
const MOST_AT_ONCE: usize = 1 << 30;

/// The length of a short, fixed piece of memory as Windows counts it.
const fn length(bytes: &[u8]) -> u32 {
    assert!(bytes.len() <= MOST_AT_ONCE);
    #[expect(clippy::cast_possible_truncation, reason = "checked on the line above")]
    {
        bytes.len() as u32
    }
}

/// A SHA-256 in the making.
pub(super) struct Hasher(BCRYPT_HASH_HANDLE);

impl Hasher {
    /// Begins one.
    pub(super) fn new() -> Result<Self, NTSTATUS> {
        let mut hash: BCRYPT_HASH_HANDLE = null_mut();
        // SAFETY: the algorithm is one Windows always has open, `hash` is
        // valid for a write, and Windows keeps the state of the hash in
        // memory of its own, as no memory is given for it. No secret is
        // given.
        let status = unsafe {
            BCryptCreateHash(
                BCRYPT_SHA256_ALG_HANDLE,
                &raw mut hash,
                null_mut(),
                0,
                null(),
                0,
                0,
            )
        };
        if status == STATUS_SUCCESS {
            Ok(Self(hash))
        } else {
            Err(status)
        }
    }

    /// Takes in `bytes`, after whatever was taken in before.
    pub(super) fn update(&mut self, bytes: &[u8]) -> Result<(), NTSTATUS> {
        for piece in bytes.chunks(MOST_AT_ONCE) {
            // SAFETY: the hash is open, and `piece` is valid for a read of
            // the length that is given.
            let status = unsafe { BCryptHashData(self.0, piece.as_ptr(), length(piece), 0) };
            if status != STATUS_SUCCESS {
                return Err(status);
            }
        }
        Ok(())
    }

    /// The SHA-256 of everything that was taken in.
    pub(super) fn finish(self) -> Result<[u8; DIGEST_BYTES], NTSTATUS> {
        let mut digest = [0; DIGEST_BYTES];
        // SAFETY: the hash is open, and `digest` is valid for a write of
        // the length that is given, which is that of a SHA-256.
        let status = unsafe { BCryptFinishHash(self.0, digest.as_mut_ptr(), length(&digest), 0) };
        if status == STATUS_SUCCESS {
            Ok(digest)
        } else {
            Err(status)
        }
    }
}

impl Drop for Hasher {
    fn drop(&mut self) {
        // SAFETY: the hash is open and is not used again.
        unsafe { BCryptDestroyHash(self.0) };
    }
}

/// The SHA-256 of `bytes`.
pub(super) fn sha256(bytes: &[u8]) -> Result<[u8; DIGEST_BYTES], NTSTATUS> {
    let mut hasher = Hasher::new()?;
    hasher.update(bytes)?;
    hasher.finish()
}

/// A key Windows has taken in, given back when dropped.
struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is open and is not used again.
        unsafe { BCryptDestroyKey(self.0) };
    }
}

/// Whether `signature` is one that the other half of `key` made on what
/// has the SHA-256 `digest`.
///
/// A signature that is no signature at all, such as one of zeros, is one
/// the key did not make. An error is Windows not being able to tell, which
/// includes a key that is not a point on the curve.
pub(super) fn holds(
    key: &PublicKey,
    digest: &[u8; DIGEST_BYTES],
    signature: &[u8; SIGNATURE_BYTES],
) -> Result<bool, NTSTATUS> {
    // What Windows takes a public key as: `BCRYPT_ECCKEY_BLOB`, which is
    // which key it is and how long a coordinate is, and then the two
    // coordinates.
    let mut blob = [0_u8; 8 + 64];
    blob[..4].copy_from_slice(&BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob[4..8].copy_from_slice(&COORDINATE_BYTES.to_le_bytes());
    blob[8..].copy_from_slice(&key.0);

    let mut handle: BCRYPT_KEY_HANDLE = null_mut();
    // SAFETY: the algorithm is one Windows always has open, the kind of
    // blob is a constant that ends with a NUL, `handle` is valid for a
    // write, and `blob` is valid for a read of the length that is given.
    // It is not told to take the key unchecked; that it refuses a point
    // that is not on the curve is something a test holds it to.
    let status = unsafe {
        BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            null_mut(),
            BCRYPT_ECCPUBLIC_BLOB,
            &raw mut handle,
            blob.as_ptr(),
            length(&blob),
            0,
        )
    };
    if status != STATUS_SUCCESS {
        return Err(status);
    }
    let key = Key(handle);

    // SAFETY: the key is open, the digest and the signature are valid for
    // reads of the lengths that are given, and a signature of this kind
    // has no padding to describe.
    let status = unsafe {
        BCryptVerifySignature(
            key.0,
            null(),
            digest.as_ptr(),
            length(digest),
            signature.as_ptr(),
            length(signature),
            0,
        )
    };
    match status {
        STATUS_SUCCESS => Ok(true),
        // The second is what numbers that cannot be a signature get.
        STATUS_INVALID_SIGNATURE | STATUS_INVALID_PARAMETER => Ok(false),
        status => Err(status),
    }
}
