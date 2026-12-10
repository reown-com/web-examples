//! A P-384 key held in process memory. For tests and local development only: in production the
//! key belongs in KMS (or an HSM), where it can't be read out.

use {
    super::KeySigner,
    crate::jwt::PublicJwk,
    async_trait::async_trait,
    p384::ecdsa::{Signature, SigningKey, signature::Signer as _},
};

pub struct LocalSigner {
    key: SigningKey,
    jwk: PublicJwk,
}

impl LocalSigner {
    pub fn from_secret_bytes(d: &[u8]) -> anyhow::Result<Self> {
        let key = SigningKey::from_slice(d)?;
        let jwk = PublicJwk::from_key(&key.verifying_key().into());
        Ok(Self { key, jwk })
    }

    /// From a private JWK (`{ kty, crv, x, y, d, ... }`), the `APP_SIGNATURE_PRIVATE_JWK` format
    /// `v3/dapp/scripts/app-signature-keys.mjs` prints.
    pub fn from_jwk(jwk_json: &str) -> anyhow::Result<Self> {
        #[derive(serde::Deserialize)]
        struct Private {
            crv: String,
            d: String,
        }
        let p: Private = serde_json::from_str(jwk_json)?;
        anyhow::ensure!(
            p.crv == "P-384",
            "App Signatures need a P-384 key, got {}",
            p.crv
        );
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        Self::from_secret_bytes(&URL_SAFE_NO_PAD.decode(p.d)?)
    }

    pub fn random() -> Self {
        let key = SigningKey::random(&mut p384::elliptic_curve::rand_core::OsRng);
        let jwk = PublicJwk::from_key(&key.verifying_key().into());
        Self { key, jwk }
    }
}

#[async_trait]
impl KeySigner for LocalSigner {
    fn public_jwk(&self) -> &PublicJwk {
        &self.jwk
    }

    async fn sign_raw(&self, message: &[u8]) -> anyhow::Result<[u8; 96]> {
        let sig: Signature = self.key.sign(message);
        let sig = sig.normalize_s().unwrap_or(sig);
        let mut out = [0u8; 96];
        out.copy_from_slice(&sig.to_bytes());
        Ok(out)
    }
}
