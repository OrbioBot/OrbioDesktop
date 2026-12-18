use base64::Engine;
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};

use crate::ClientError;

pub const PUBLIC_KEY_BYTES: usize = ed25519_dalek::PUBLIC_KEY_LENGTH;
pub const SIGNATURE_BYTES: usize = ed25519_dalek::SIGNATURE_LENGTH;
const SECRET_BYTES: usize = ed25519_dalek::SECRET_KEY_LENGTH;

/// One device identity. The secret stays in the OS keychain; only the public
/// key and a signed request ever leave the computer.
pub struct DeviceIdentity {
    signing_key: SigningKey,
}

impl std::fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("public_key", &self.public_key_base64())
            .finish_non_exhaustive()
    }
}

impl Clone for DeviceIdentity {
    fn clone(&self) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&self.signing_key.to_bytes()),
        }
    }
}

impl DeviceIdentity {
    pub fn generate() -> Self {
        Self {
            signing_key: SigningKey::generate(&mut OsRng),
        }
    }

    pub fn from_secret_bytes(bytes: [u8; SECRET_BYTES]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&bytes),
        }
    }

    pub fn from_secret_base64(value: &str) -> Result<Self, ClientError> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(value.trim())
            .map_err(|_| ClientError::Signing)?;
        let secret: [u8; SECRET_BYTES] = bytes.try_into().map_err(|_| ClientError::Signing)?;
        Ok(Self::from_secret_bytes(secret))
    }

    pub fn secret_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(self.signing_key.to_bytes())
    }

    pub fn public_key_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD
            .encode(self.signing_key.verifying_key().as_bytes())
    }

    pub fn sign(&self, payload: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(self.signing_key.sign(payload).to_bytes())
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.signing_key.verifying_key()
    }
}

/// The signature input shared with the Go server:
/// METHOD + "\n" + PATH + "\n" + TIMESTAMP + "\n" + NONCE + "\n" + SHA256_HEX(body)
pub fn signature_payload(
    method: &str,
    path: &str,
    timestamp: &str,
    nonce: &str,
    body: &[u8],
) -> Vec<u8> {
    let digest = Sha256::digest(body);
    format!(
        "{method}\n{path}\n{timestamp}\n{nonce}\n{}",
        hex::encode(digest)
    )
    .into_bytes()
}

pub fn new_nonce() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

pub fn verify_signature(public_key_b64: &str, signature_b64: &str, payload: &[u8]) -> bool {
    let Ok(public) = base64::engine::general_purpose::STANDARD.decode(public_key_b64.trim()) else {
        return false;
    };
    let Ok(signature) = base64::engine::general_purpose::STANDARD.decode(signature_b64.trim())
    else {
        return false;
    };
    let Ok(public) = <[u8; PUBLIC_KEY_BYTES]>::try_from(public) else {
        return false;
    };
    let Ok(signature) = ed25519_dalek::Signature::from_slice(&signature) else {
        return false;
    };
    VerifyingKey::from_bytes(&public)
        .map(|key| key.verify_strict(payload, &signature).is_ok())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_payload_matches_the_server_contract() {
        let payload =
            signature_payload("POST", "/api/v1/device/sync", "1700000000", "abc", b"body");
        let digest = Sha256::digest(b"body");
        assert_eq!(
            String::from_utf8(payload).unwrap(),
            format!(
                "POST\n/api/v1/device/sync\n1700000000\nabc\n{}",
                hex::encode(digest)
            )
        );
    }

    #[test]
    fn device_identity_round_trips_and_signs() {
        let identity = DeviceIdentity::generate();
        let public = identity.public_key_base64();
        let restored = DeviceIdentity::from_secret_base64(&identity.secret_base64()).unwrap();
        assert_eq!(public, restored.public_key_base64());

        let payload = b"hello";
        let signature = identity.sign(payload);
        assert!(verify_signature(&public, &signature, payload));
        assert!(!verify_signature(&public, &signature, b"tampered"));
    }

    #[test]
    fn public_key_and_signature_have_expected_lengths() {
        let identity = DeviceIdentity::generate();
        let public = base64::engine::general_purpose::STANDARD
            .decode(identity.public_key_base64())
            .unwrap();
        let signature = base64::engine::general_purpose::STANDARD
            .decode(identity.sign(b"x"))
            .unwrap();
        assert_eq!(public.len(), PUBLIC_KEY_BYTES);
        assert_eq!(signature.len(), SIGNATURE_BYTES);
    }
}
