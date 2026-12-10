//! AWS KMS signing. The key must be an asymmetric `SIGN_VERIFY` key with key spec
//! `ECC_NIST_P384` (ES384); KMS signs a SHA-384 digest with `ECDSA_SHA_384` and returns DER.
//!
//! ```sh
//! aws kms create-key --key-spec ECC_NIST_P384 --key-usage SIGN_VERIFY \
//!   --description "Verify v4 App Signature key for app.example.com"
//! ```
//!
//! The service's IAM role needs only `kms:Sign` and `kms:GetPublicKey` on that key.

use {
    super::{KeySigner, der_to_raw},
    crate::jwt::PublicJwk,
    async_trait::async_trait,
    aws_sdk_kms::{
        Client,
        primitives::Blob,
        types::{KeySpec, MessageType, SigningAlgorithmSpec},
    },
    p384::pkcs8::DecodePublicKey as _,
    sha2::{Digest as _, Sha384},
};

pub struct KmsSigner {
    client: Client,
    key_id: String,
    jwk: PublicJwk,
}

impl KmsSigner {
    /// Loads the public key once, at startup, so `kid` is fixed for the process's lifetime and a
    /// wrong key spec fails fast instead of on the first request.
    pub async fn new(client: Client, key_id: String) -> anyhow::Result<Self> {
        let out = client.get_public_key().key_id(&key_id).send().await?;
        anyhow::ensure!(
            out.key_spec() == Some(&KeySpec::EccNistP384),
            "KMS key {key_id} must be ECC_NIST_P384 (ES384), got {:?}",
            out.key_spec()
        );
        let der = out
            .public_key()
            .ok_or_else(|| anyhow::anyhow!("KMS returned no public key"))?;
        let key = p384::PublicKey::from_public_key_der(der.as_ref())?;
        Ok(Self {
            client,
            key_id,
            jwk: PublicJwk::from_key(&key),
        })
    }

    pub async fn from_env(key_id: String) -> anyhow::Result<Self> {
        let config = aws_config::load_from_env().await;
        Self::new(Client::new(&config), key_id).await
    }
}

#[async_trait]
impl KeySigner for KmsSigner {
    fn public_jwk(&self) -> &PublicJwk {
        &self.jwk
    }

    async fn sign_raw(&self, message: &[u8]) -> anyhow::Result<[u8; 96]> {
        let digest = Sha384::digest(message);
        let out = self
            .client
            .sign()
            .key_id(&self.key_id)
            .message(Blob::new(digest.to_vec()))
            .message_type(MessageType::Digest)
            .signing_algorithm(SigningAlgorithmSpec::EcdsaSha384)
            .send()
            .await?;
        let der = out
            .signature()
            .ok_or_else(|| anyhow::anyhow!("KMS returned no signature"))?;
        der_to_raw(der.as_ref())
    }
}
