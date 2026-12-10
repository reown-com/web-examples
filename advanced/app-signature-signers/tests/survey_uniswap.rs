//! A survey, not a test: replays every Uniswap transaction in the last `SURVEY_BLOCKS` mainnet
//! blocks and prints each verdict. Useful when calibrating the policy against what is actually
//! sent on-chain (much of it by bots and other integrators, which the policy rightly refuses).
//!
//! `RPC_URL_1=... SURVEY_BLOCKS=20 cargo test --test survey_uniswap -- --ignored --nocapture`

mod common;

use {
    alloy::providers::{Provider, ProviderBuilder},
    app_signature_signers::apps::uniswap::{self, addresses},
    serde_json::Value,
    std::collections::BTreeMap,
};

#[tokio::test]
#[ignore = "a survey against live mainnet; run explicitly"]
async fn survey_recent_mainnet_transactions() -> anyhow::Result<()> {
    let Some(url) = common::rpc(1) else {
        return Ok(());
    };
    let blocks: u64 = std::env::var("SURVEY_BLOCKS")
        .ok()
        .and_then(|b| b.parse().ok())
        .unwrap_or(5);
    let d = addresses::deployment(1).unwrap();
    let targets: Vec<_> = d
        .app_contracts()
        .into_iter()
        .chain([d.wrapped_native])
        .collect();
    let p = ProviderBuilder::new().connect_http(url.parse()?);
    let head = p.get_block_number().await?;
    let policy = uniswap::policy()?;
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    for n in (head - blocks + 1)..=head {
        let b: Value = p
            .raw_request("eth_getBlockByNumber".into(), (format!("0x{n:x}"), true))
            .await?;
        for tx in b["transactions"].as_array().into_iter().flatten() {
            let Some(to) = tx["to"].as_str().and_then(|t| t.parse().ok()) else {
                continue;
            };
            let input = tx["input"].as_str().unwrap_or_default();
            let approve_permit2 = input.starts_with("0x095ea7b3")
                && input.len() >= 74
                && input[34..74].eq_ignore_ascii_case("000000000022d473030f116ddee9f6b43ac78ba3");
            if !targets.contains(&to) && !approve_permit2 {
                continue;
            }
            let hash = tx["hash"].as_str().unwrap().parse()?;
            let verdict =
                match common::decide(policy.clone(), &url, 1, hash, "app.uniswap.org").await {
                    Ok(Ok(a)) => format!("signed ({})", a.kind),
                    Ok(Err(r)) => format!("refused {}", r.code),
                    Err(e) => format!("error {e}"),
                };
            println!("{hash} {verdict}");
            if let Ok(Err(r)) =
                common::decide(policy.clone(), &url, 1, hash, "app.uniswap.org").await
            {
                println!("    {}", r.reason);
            }
            *tally
                .entry(verdict.split(' ').take(2).collect::<Vec<_>>().join(" "))
                .or_default() += 1;
        }
    }
    println!("{tally:#?}");
    Ok(())
}
