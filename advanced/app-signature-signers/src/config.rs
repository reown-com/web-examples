//! Configuration, from environment variables only. No secret is ever read from a file in the
//! repository: the KMS key id, RPC URLs and Tenderly key come from the environment.
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `APP` | required | The app policy: one of `apps::IDS`, e.g. `uniswap` |
//! | `APP_DOMAINS` | required | Hostnames the published key covers, e.g. `app.uniswap.org`. `iss` is the request's `Origin` host, which must be one of these |
//! | `ALLOWED_ORIGINS` | `https://<each domain>` | CORS allowlist (exact origins) |
//! | `ALLOW_MISSING_ORIGIN` | `false` | Sign requests without an `Origin` header (native apps), with `iss` = the first domain |
//! | `SIGNER` | `kms` | `kms` (`AWS_KMS_KEY_ID`, AWS credentials from the environment) or `local` (`APP_SIGNATURE_PRIVATE_JWK`, development only) |
//! | `SIMULATOR` | `anvil` | `anvil` (`RPC_URL_<chainId>` per chain), `tenderly` (`TENDERLY_ACCOUNT`, `TENDERLY_PROJECT`, `TENDERLY_ACCESS_KEY`) or `none` (transactions are then refused) |
//! | `SIGN_CONNECTIONS` | `true` | Sign connection requests |
//! | `BLOCKLIST` | empty | Comma-separated addresses never signed for |
//! | `RATE_LIMIT_PER_MINUTE` | `120` | Per client IP |
//! | `TRUST_X_FORWARDED_FOR` | `false` | Take the client IP from the rightmost `X-Forwarded-For` entry (behind a load balancer) |
//! | `ALLOWED_ORGANIZATIONS` | empty | For the served `/.well-known/wc-domain-verify.json` |
//! | `LISTEN_ADDR` | `0.0.0.0:8080` | |
//!
//! Apps read their own variables (prefixed with the app id), see each app's module.

use std::net::SocketAddr;

#[derive(Debug, Clone)]
pub struct Config {
    pub app: String,
    pub domains: Vec<String>,
    pub allowed_origins: Vec<String>,
    pub allow_missing_origin: bool,
    pub signer: SignerConfig,
    pub simulator: SimulatorConfig,
    pub sign_connections: bool,
    pub blocklist: String,
    pub rate_limit_per_minute: u32,
    pub trust_x_forwarded_for: bool,
    pub allowed_organizations: Vec<String>,
    pub listen: SocketAddr,
}

#[derive(Debug, Clone)]
pub enum SignerConfig {
    Kms {
        key_id: String,
    },
    /// The private JWK itself (never logged).
    Local {
        jwk: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimulatorConfig {
    Anvil,
    Tenderly,
    None,
}

fn var(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty())
}

fn flag(k: &str, default: bool) -> anyhow::Result<bool> {
    match var(k).as_deref() {
        None => Ok(default),
        Some("true" | "1" | "on") => Ok(true),
        Some("false" | "0" | "off") => Ok(false),
        Some(v) => anyhow::bail!("{k}={v}: expected true or false"),
    }
}

fn list(k: &str) -> Vec<String> {
    var(k)
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let app = var("APP")
            .ok_or_else(|| anyhow::anyhow!("APP is not set (one of {:?})", crate::apps::IDS))?;
        let domains: Vec<String> = list("APP_DOMAINS")
            .into_iter()
            .map(|d| d.to_ascii_lowercase())
            .collect();
        anyhow::ensure!(!domains.is_empty(), "APP_DOMAINS is not set");
        for d in &domains {
            anyhow::ensure!(
                !d.contains(['/', ':']) && d.contains('.') || d == "localhost",
                "APP_DOMAINS entry {d} must be a bare hostname"
            );
        }
        let allowed_origins = match list("ALLOWED_ORIGINS") {
            o if o.is_empty() => domains.iter().map(|d| format!("https://{d}")).collect(),
            o => o,
        };
        let signer = match var("SIGNER").as_deref().unwrap_or("kms") {
            "kms" => SignerConfig::Kms {
                key_id: var("AWS_KMS_KEY_ID")
                    .ok_or_else(|| anyhow::anyhow!("AWS_KMS_KEY_ID is not set"))?,
            },
            "local" => SignerConfig::Local {
                jwk: var("APP_SIGNATURE_PRIVATE_JWK")
                    .ok_or_else(|| anyhow::anyhow!("APP_SIGNATURE_PRIVATE_JWK is not set"))?,
            },
            other => anyhow::bail!("SIGNER={other}: expected kms or local"),
        };
        let simulator = match var("SIMULATOR").as_deref().unwrap_or("anvil") {
            "anvil" => SimulatorConfig::Anvil,
            "tenderly" => SimulatorConfig::Tenderly,
            "none" => SimulatorConfig::None,
            other => anyhow::bail!("SIMULATOR={other}: expected anvil, tenderly or none"),
        };
        Ok(Self {
            app,
            domains,
            allowed_origins,
            allow_missing_origin: flag("ALLOW_MISSING_ORIGIN", false)?,
            signer,
            simulator,
            sign_connections: flag("SIGN_CONNECTIONS", true)?,
            blocklist: var("BLOCKLIST").unwrap_or_default(),
            rate_limit_per_minute: var("RATE_LIMIT_PER_MINUTE")
                .map(|v| v.parse())
                .transpose()?
                .unwrap_or(120),
            trust_x_forwarded_for: flag("TRUST_X_FORWARDED_FOR", false)?,
            allowed_organizations: list("ALLOWED_ORGANIZATIONS"),
            listen: var("LISTEN_ADDR")
                .as_deref()
                .unwrap_or("0.0.0.0:8080")
                .parse()?,
        })
    }
}
