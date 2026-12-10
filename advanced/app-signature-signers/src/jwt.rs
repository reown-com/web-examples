//! The App Signature itself: a compact JWS (ES384) over `{ iss, sub, cnx?, exp }`.
//!
//! Matches what the Relay and wallet SDKs verify (see README.md, "The App Signature format"):
//! - header `{ "alg": "ES384", "typ": "JWT", "kid": "<RFC 7638 thumbprint of the signing key>" }`;
//!   the Relay and wallets refuse a signature without `kid`, or whose `kid` isn't the thumbprint
//!   of one of the domain's published keys;
//! - `iss`: the bare lowercase hostname the frontend runs on (the browser's `Origin` host);
//! - `sub`: base64url (no padding) SHA-256 of the exact `requestJson` UTF-8 bytes;
//! - `cnx`: copied verbatim from the SDK when it passes one (Sign v3);
//! - `exp`: unix seconds, `now + 120`. The Relay refuses more than 10 minutes ahead.

use {
    base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD},
    serde::{Deserialize, Serialize},
    sha2::{Digest as _, Sha256},
};

/// JWS `alg` of an App Signature. ES256 is refused by the Relay.
pub const ALG: &str = "ES384";

/// How long a signature is valid for, in seconds. It only has to cover the trip from this
/// backend to the Relay; the SDK asks again for a send retried after `exp`.
pub const LIFETIME_SECS: u64 = 120;

/// The Relay's maximum: `exp` at most 10 minutes ahead.
pub const MAX_LIFETIME_SECS: u64 = 600;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Header {
    pub alg: String,
    pub typ: String,
    pub kid: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Claims {
    pub iss: String,
    pub sub: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cnx: Option<String>,
    pub exp: u64,
}

impl Claims {
    /// Claims for `request_json`, the exact text the SDK hands the frontend's callback.
    pub fn new(iss: &str, request_json: &str, cnx: Option<String>, now: u64) -> Self {
        Self {
            iss: iss.to_owned(),
            sub: sub_of(request_json),
            cnx,
            exp: now + LIFETIME_SECS,
        }
    }
}

/// `sub`: base64url (no padding) SHA-256 of the request's UTF-8 bytes.
pub fn sub_of(request_json: &str) -> String {
    b64u(&Sha256::digest(request_json.as_bytes()))
}

pub fn b64u(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `base64url(header) . base64url(claims)`: the bytes the key signs.
pub fn signing_input(header: &Header, claims: &Claims) -> String {
    let header = serde_json::to_vec(header).expect("header serializes");
    let claims = serde_json::to_vec(claims).expect("claims serialize");
    format!("{}.{}", b64u(&header), b64u(&claims))
}

/// The finished compact JWS, from the signing input and the raw 96-byte `r || s` signature.
pub fn assemble(signing_input: &str, signature: &[u8; 96]) -> String {
    format!("{signing_input}.{}", b64u(signature))
}

/// The public half of a P-384 signing key, as published in `wc-domain-verify.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicJwk {
    pub kty: String,
    pub crv: String,
    pub x: String,
    pub y: String,
    pub kid: String,
    pub alg: String,
    #[serde(rename = "use")]
    pub use_: String,
}

impl PublicJwk {
    pub fn from_key(key: &p384::PublicKey) -> Self {
        use p384::elliptic_curve::sec1::ToEncodedPoint as _;
        let point = key.to_encoded_point(false);
        let x = b64u(point.x().expect("uncompressed point has x"));
        let y = b64u(point.y().expect("uncompressed point has y"));
        let kid = thumbprint("P-384", &x, &y);
        Self {
            kty: "EC".into(),
            crv: "P-384".into(),
            x,
            y,
            kid,
            alg: ALG.into(),
            use_: "sig".into(),
        }
    }
}

/// RFC 7638 JWK thumbprint of an EC key: SHA-256 over the required members in lexicographic
/// order, no whitespace, base64url. This is the `kid` the Relay and wallets require.
pub fn thumbprint(crv: &str, x: &str, y: &str) -> String {
    let canonical = format!(r#"{{"crv":"{crv}","kty":"EC","x":"{x}","y":"{y}"}}"#);
    b64u(&Sha256::digest(canonical.as_bytes()))
}

/// The public document the app's domain serves at `/.well-known/wc-domain-verify.json`. The
/// domain must also publish `sha256=<base64url SHA-256 of this document>` as a TXT record at
/// `_wc_domain_verify.<domain>`, see [`txt_record`].
pub fn domain_document(allowed_organizations: &[String], keys: &[PublicJwk]) -> serde_json::Value {
    serde_json::json!({
        "allowed_organizations": allowed_organizations,
        "keys": keys,
    })
}

/// The `_wc_domain_verify.<domain>` TXT value for the exact bytes of the served document.
pub fn txt_record(document_bytes: &[u8]) -> String {
    format!("sha256={}", b64u(&Sha256::digest(document_bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_is_base64url_sha256_without_padding() {
        // SHA-256("") = e3b0c442...
        assert_eq!(sub_of(""), "47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU");
    }

    #[test]
    fn thumbprint_matches_rfc7638_member_order() {
        // Same canonical form app-signature-keys.mjs in the v3 examples hashes.
        let t = thumbprint("P-384", "AAA", "BBB");
        let expected = b64u(&Sha256::digest(
            br#"{"crv":"P-384","kty":"EC","x":"AAA","y":"BBB"}"#,
        ));
        assert_eq!(t, expected);
    }

    #[test]
    fn claims_expire_after_two_minutes_and_skip_absent_cnx() {
        let c = Claims::new("app.uniswap.org", "{}", None, 1000);
        assert_eq!(c.exp, 1120);
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("cnx"));
    }
}
