//! `app-signature-signer`: serves one app's App Signatures.
//!
//! `app-signature-signer` runs the HTTP service (configuration in `src/config.rs`).
//! `app-signature-signer domain-document` prints the `/.well-known/wc-domain-verify.json` the
//! app's domain must serve, and the matching `_wc_domain_verify.<domain>` TXT record.

use {
    app_signature_signers::{
        apps,
        config::{Config, SignerConfig, SimulatorConfig},
        engine::Engine,
        filters::blocklist::Blocklist,
        jwt,
        server::{self, AppState},
        signer::{KeySigner, KmsSigner, LocalSigner},
        simulate::{Simulator, anvil::AnvilSimulator, tenderly::TenderlySimulator},
    },
    std::{net::SocketAddr, sync::Arc},
    tracing_subscriber::EnvFilter,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .json()
        .init();
    let config = Config::from_env()?;
    let signer: Arc<dyn KeySigner> = match &config.signer {
        SignerConfig::Kms { key_id } => Arc::new(KmsSigner::from_env(key_id.clone()).await?),
        SignerConfig::Local { jwk } => Arc::new(LocalSigner::from_jwk(jwk)?),
    };
    if std::env::args().nth(1).as_deref() == Some("domain-document") {
        let doc = jwt::domain_document(
            &config.allowed_organizations,
            &[signer.public_jwk().clone()],
        );
        let bytes = serde_json::to_vec_pretty(&doc)?;
        println!("# https://<domain>/.well-known/wc-domain-verify.json (serve these exact bytes)");
        println!("{}", String::from_utf8(bytes.clone())?);
        println!("\n# TXT record at _wc_domain_verify.<domain>");
        println!("{}", jwt::txt_record(&bytes));
        return Ok(());
    }
    let policy = apps::build(&config.app)?;
    let simulator: Option<Arc<dyn Simulator>> = match config.simulator {
        SimulatorConfig::Anvil => Some(Arc::new(AnvilSimulator::from_env(&policy.chains()))),
        SimulatorConfig::Tenderly => Some(Arc::new(TenderlySimulator::from_env()?)),
        SimulatorConfig::None => None,
    };
    tracing::info!(app = config.app, kid = signer.public_jwk().kid, domains = ?config.domains, "starting");
    let state = Arc::new(AppState {
        engine: Engine {
            policy,
            simulator,
            blocklist: Blocklist::parse(&config.blocklist)?,
            sign_connections: config.sign_connections,
        },
        signer,
        domains: config.domains.clone(),
        allow_missing_origin: config.allow_missing_origin,
        allowed_organizations: config.allowed_organizations.clone(),
        trust_x_forwarded_for: config.trust_x_forwarded_for,
        limiter: AppState::limiter(config.rate_limit_per_minute),
        now: None,
    });
    let app = server::router(state, &config.allowed_origins);
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
