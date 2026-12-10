//! Signing keys: AWS KMS (production) or a local P-384 key (tests and local development).
//!
//! Both produce the raw 96-byte `r || s` ES384 signature JWS wants. Every signature is checked
//! against the public key before it leaves the service, so a KMS key that isn't the one whose
//! thumbprint is the `kid` can never produce a JWT.

mod kms;
mod local;

pub use {kms::KmsSigner, local::LocalSigner};

use {
    crate::jwt::{self, Claims, Header, PublicJwk},
    async_trait::async_trait,
    p384::ecdsa::{Signature, VerifyingKey, signature::Verifier as _},
};

#[async_trait]
pub trait KeySigner: Send + Sync {
    /// The public key, with `kid` its RFC 7638 thumbprint.
    fn public_jwk(&self) -> &PublicJwk;
    /// ECDSA P-384 over SHA-384 of `message`: the raw `r || s`.
    async fn sign_raw(&self, message: &[u8]) -> anyhow::Result<[u8; 96]>;
}

/// Signs `claims` as an App Signature JWT with `signer`'s key.
pub async fn sign_jwt(signer: &dyn KeySigner, claims: &Claims) -> anyhow::Result<String> {
    let jwk = signer.public_jwk();
    let header = Header {
        alg: jwt::ALG.into(),
        typ: "JWT".into(),
        kid: jwk.kid.clone(),
    };
    let input = jwt::signing_input(&header, claims);
    let sig = signer.sign_raw(input.as_bytes()).await?;
    verify(jwk, input.as_bytes(), &sig)?;
    Ok(jwt::assemble(&input, &sig))
}

/// Checks a raw `r || s` signature against a published JWK.
pub fn verify(jwk: &PublicJwk, message: &[u8], sig: &[u8; 96]) -> anyhow::Result<()> {
    let key = verifying_key(jwk)?;
    let sig = Signature::from_slice(sig)?;
    key.verify(message, &sig)
        .map_err(|_| anyhow::anyhow!("signature doesn't verify against the published key"))
}

pub fn verifying_key(jwk: &PublicJwk) -> anyhow::Result<VerifyingKey> {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    let x = URL_SAFE_NO_PAD.decode(&jwk.x)?;
    let y = URL_SAFE_NO_PAD.decode(&jwk.y)?;
    anyhow::ensure!(x.len() == 48 && y.len() == 48, "not a P-384 point");
    let mut sec1 = Vec::with_capacity(97);
    sec1.push(4);
    sec1.extend_from_slice(&x);
    sec1.extend_from_slice(&y);
    Ok(VerifyingKey::from_sec1_bytes(&sec1)?)
}

/// DER ECDSA signature (what KMS returns) to the fixed-size `r || s` JWS uses, with `s`
/// normalized to the lower half of the curve order. ES384 verifiers accept either half, but
/// normalizing makes each signature's encoding unique.
pub fn der_to_raw(der: &[u8]) -> anyhow::Result<[u8; 96]> {
    let sig = Signature::from_der(der)?;
    let sig = sig.normalize_s().unwrap_or(sig);
    let mut out = [0u8; 96];
    out.copy_from_slice(&sig.to_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use {super::*, p384::ecdsa::SigningKey};

    #[test]
    fn der_round_trips_to_raw_and_verifies() {
        let key = SigningKey::from_slice(&[7u8; 48]).unwrap();
        let msg = b"hello";
        let sig: Signature = p384::ecdsa::signature::Signer::sign(&key, msg);
        let raw = der_to_raw(sig.to_der().as_bytes()).unwrap();
        let jwk = PublicJwk::from_key(&key.verifying_key().into());
        verify(&jwk, msg, &raw).unwrap();
        // s is in the lower half.
        let parsed = Signature::from_slice(&raw).unwrap();
        assert!(parsed.normalize_s().is_none());
    }

    #[tokio::test]
    async fn jwt_header_carries_thumbprint_kid_and_verifies() {
        let signer = LocalSigner::from_secret_bytes(&[9u8; 48]).unwrap();
        let claims = Claims::new("app.uniswap.org", r#"{"a":1}"#, Some("cnx1".into()), 10);
        let token = sign_jwt(&signer, &claims).await.unwrap();
        let parts: Vec<_> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
        let header: Header =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
        assert_eq!(header.alg, "ES384");
        assert_eq!(header.kid, signer.public_jwk().kid);
        let sig: [u8; 96] = URL_SAFE_NO_PAD
            .decode(parts[2])
            .unwrap()
            .try_into()
            .unwrap();
        verify(
            signer.public_jwk(),
            format!("{}.{}", parts[0], parts[1]).as_bytes(),
            &sig,
        )
        .unwrap();
    }
}
