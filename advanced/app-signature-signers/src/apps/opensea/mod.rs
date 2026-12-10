//! OpenSea: what opensea.io asks a wallet for, and how each is checked.
//!
//! | Request | Decoder | Rules |
//! |---|---|---|
//! | Listing or offer: Seaport 1.6 `OrderComponents` (EIP-712) | [`orders`] | your order; shape is a listing, an offer or a private listing; fees capped; price fair ([`pricing`]); zone, conduit, end time |
//! | Bulk listing / offer: Seaport `BulkOrder` (EIP-712 merkle tree) | [`seaport::bulk_leaves`], [`orders`] | every leaf decoded; each one is padding or passes the single-order rules |
//! | Buy: `fulfillBasicOrder`, `fulfillBasicOrder_efficient_6GL6yc`, `fulfillOrder`, `fulfillAdvancedOrder`, `fulfillAvailableOrders`, `fulfillAvailableAdvancedOrders` | [`fills`] | NFTs to you; you pay at most the consideration; price not far above the floor; you receive an NFT (simulation) |
//! | Accept an offer: the same calls, or `matchAdvancedOrders` with your counter-listing | [`fills`], [`orders`] | you give only the NFTs asked for; fees capped; price not far below the floor; you net the proceeds (simulation) |
//! | Private listing purchase: `matchOrders` / `matchAdvancedOrders` with your counter order | [`fills`] | the NFT is sent to you by the seller's order; price check |
//! | Cancel: `cancel`, `incrementCounter`; `validate` (checked like signing) | [`fills`] | |
//! | NFT `setApprovalForAll` / `approve`, ERC-20 `approve` | shared [`crate::filters::tokens`] | only to OpenSea's conduits |
//! | Wrap / unwrap ETH (offers are in WETH) | shared | the chain's wrapped native token |
//! | Sign in with Ethereum (`personal_sign`) | here | domain `opensea.io`, URI on it, your address, an OpenSea chain |
//!
//! Every transaction is simulated. Configuration:
//! - `OPENSEA_MAX_FEE_BPS`: the largest marketplace fee share, default 250 (OpenSea charges
//!   0.5-1% today; 2.5% historically).
//! - `OPENSEA_ALLOWED_ZONES`: extra zones collections require (`requiredZone`), comma-separated.
//! - `OPENSEA_PAYMENT_TOKENS`: extra payment currencies (`<chainId>:<token>`, comma-separated),
//!   e.g. a chain's USDC. They are never valued against floors.
//! - `OPENSEA_DOMAIN`: the sign-in domain, default `opensea.io`.
//! - The price rules in [`pricing`]: `OPENSEA_COLLECTIONS`, `OPENSEA_MIN_PRICE_WEI`,
//!   `OPENSEA_MAX_BELOW_FLOOR_BPS`, `OPENSEA_MAX_ABOVE_FLOOR_BPS`, `OPENSEA_REQUIRE_FLOOR`,
//!   `OPENSEA_MAX_CREATOR_FEE_BPS`.

pub mod addresses;
pub mod fills;
pub mod orders;
pub mod pricing;
pub mod seaport;

use {
    crate::{
        filters::{
            flows,
            tokens::{self, Wrap},
            typed_data,
        },
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::Deployment,
    alloy::primitives::{Address, I256, U256},
    fills::Receipts,
    pricing::{PriceCodes, PriceRules},
    std::{
        collections::{BTreeMap, BTreeSet},
        str::FromStr,
        sync::Arc,
    },
};

pub const PRICE_CODES: PriceCodes = PriceCodes {
    below_floor: "opensea_price_below_floor",
    above_floor: "opensea_price_above_floor",
    unpriced: "opensea_unpriced",
    fees: "opensea_fees",
};

pub struct OpenSea {
    pub prices: PriceRules,
    pub extra_zones: BTreeSet<Address>,
    pub extra_currencies: BTreeMap<u64, BTreeSet<Address>>,
    pub domain: String,
}

fn env_addresses(k: &str) -> anyhow::Result<BTreeSet<Address>> {
    std::env::var(k)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Address::from_str(s).map_err(|e| anyhow::anyhow!("{k}: {s}: {e}")))
        .collect()
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let max_bps = std::env::var("OPENSEA_MAX_FEE_BPS").ok().map(|v| v.parse()).transpose()?.unwrap_or(250);
    anyhow::ensure!(max_bps <= 1_000, "OPENSEA_MAX_FEE_BPS above 10% is refused");
    let mut extra_currencies: BTreeMap<u64, BTreeSet<Address>> = BTreeMap::new();
    for entry in std::env::var("OPENSEA_PAYMENT_TOKENS").unwrap_or_default().split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (chain, token) = entry
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("OPENSEA_PAYMENT_TOKENS: {entry} isn't <chainId>:<token>"))?;
        extra_currencies.entry(chain.parse()?).or_default().insert(Address::from_str(token)?);
    }
    Ok(Arc::new(OpenSea {
        prices: PriceRules::from_env("OPENSEA", PRICE_CODES, [addresses::FEE_RECIPIENT].into(), max_bps)?,
        extra_zones: env_addresses("OPENSEA_ALLOWED_ZONES")?,
        extra_currencies,
        domain: std::env::var("OPENSEA_DOMAIN").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "opensea.io".into()),
    }))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// Everything the order and fill checks need about one request.
pub struct Ctx<'a> {
    pub d: &'a Deployment,
    pub account: Address,
    pub now: u64,
    pub prices: &'a PriceRules,
    pub extra_zones: &'a BTreeSet<Address>,
    pub extra_currencies: Option<&'a BTreeSet<Address>>,
}

impl Ctx<'_> {
    /// Whether `currency` is the chain's ETH (native or wrapped), the unit floors are in.
    pub fn is_base(&self, currency: Address) -> bool {
        self.d.base_currencies.contains(&currency)
    }

    /// Orders may only be paid in OpenSea's currencies for the chain.
    pub fn check_currency(&self, currency: Address) -> Verdict {
        if self.is_base(currency) || self.extra_currencies.is_some_and(|s| s.contains(&currency)) {
            Ok(())
        } else {
            Err(reject("opensea_currency", format!("{currency} isn't a currency OpenSea trades in on this chain")))
        }
    }
}

impl OpenSea {
    fn ctx<'a>(&'a self, d: &'a Deployment, req: &Request) -> Ctx<'a> {
        Ctx {
            d,
            account: req.account,
            now: req.now,
            prices: &self.prices,
            extra_zones: &self.extra_zones,
            extra_currencies: self.extra_currencies.get(&d.chain_id),
        }
    }

    fn inspect_call(&self, ctx: &Ctx<'_>, insp: &mut Inspection, receipts: &mut Receipts, call: &Call) -> Verdict {
        let d = ctx.d;
        if call.to == d.seaport {
            return fills::inspect(ctx, insp, receipts, call);
        }
        if let Some(w) = tokens::decode_wrap(call, d.wrapped_native) {
            match w {
                Wrap::Deposit(v) => {
                    insp.expect.allow_outflow(Asset::Native, v);
                    insp.note(format!("wrap {v} wei"));
                }
                Wrap::Withdraw(v) => {
                    insp.expect.allow_outflow(Asset::Erc20 { token: d.wrapped_native }, v);
                    insp.note(format!("unwrap {v} wei"));
                }
            }
            insp.expect.counterparties.insert(d.wrapped_native);
            return Ok(());
        }
        // NFT approvals for listing and accepting offers, ERC-20 approvals for offers and
        // purchases in WETH or tokens: only to OpenSea's conduits.
        let conduits: BTreeSet<Address> = d.conduit_addresses().collect();
        match tokens::check_approval(call, &conduits)? {
            Some(a) => {
                insp.note(format!("approval {a:?}"));
                Ok(())
            }
            None => Err(reject(codes::CONTRACT, format!("{} isn't Seaport, and the call isn't an approval", call.to))),
        }
    }

    fn inspect_typed_data(&self, ctx: &Ctx<'_>, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        typed_data::check_domain(td, ctx.d.chain_id, &[ctx.d.seaport])?;
        let domain = &td.typed.domain;
        if domain.name.as_deref() != Some(addresses::SEAPORT_NAME) || domain.version.as_deref() != Some(addresses::SEAPORT_VERSION) {
            return Err(reject(codes::TYPED_DATA, "the domain isn't Seaport 1.6's"));
        }
        let mut insp = Inspection::default();
        match td.primary_type() {
            "OrderComponents" => {
                seaport::check_types(&td.raw, "OrderComponents")?;
                let o = orders::check_own(ctx, &seaport::OrderView::from_json(td.message())?, false)?;
                insp.note(format!("sign a {:?}", o.shape));
            }
            "BulkOrder" => {
                let height = seaport::check_types(&td.raw, "BulkOrder")?;
                let tree = td.message().get("tree").ok_or_else(|| reject(codes::TYPED_DATA, "BulkOrder without tree"))?;
                let leaves = seaport::bulk_leaves(tree, height)?;
                let mut real = 0;
                for (i, leaf) in leaves.iter().enumerate() {
                    if leaf.is_padding() {
                        continue;
                    }
                    orders::check_own(ctx, leaf, false).map_err(|e| Rejection::new(e.code, format!("bulk order {i}: {}", e.reason)))?;
                    real += 1;
                }
                if real == 0 {
                    return Err(reject(codes::TYPED_DATA, "a bulk order with no order in it"));
                }
                insp.note(format!("sign {real} orders in a bulk tree of {}", leaves.len()));
            }
            other => return Err(reject(codes::TYPED_DATA, format!("OpenSea never asks to sign {other}"))),
        }
        Ok(insp)
    }
}

/// Sign-In with Ethereum (EIP-4361), as opensea-js `siwx` builds it: the first line names the
/// domain, the second the account; `URI:` and `Chain ID:` follow.
fn check_siwe(domain: &str, account: Address, chains: &[u64], message: &[u8]) -> Verdict {
    let bad = |m: &str| Err(reject(codes::UNSUPPORTED, m.to_owned()));
    let Ok(text) = std::str::from_utf8(message) else {
        return bad("personal_sign of something that isn't a sign-in message");
    };
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let Some(d) = first.strip_suffix(" wants you to sign in with your Ethereum account:") else {
        return bad("personal_sign of something that isn't a sign-in message");
    };
    if d != domain {
        return Err(reject(codes::CONNECTION, format!("sign-in for {d}, not {domain}")));
    }
    if lines.next().and_then(|a| Address::from_str(a.trim()).ok()) != Some(account) {
        return Err(reject(codes::CONNECTION, "the sign-in message is for another account"));
    }
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
    let uri_ok = field("URI: ").and_then(|u| url::Url::parse(u).ok()).is_some_and(|u| u.host_str() == Some(domain));
    if !uri_ok {
        return Err(reject(codes::CONNECTION, format!("the sign-in URI isn't on {domain}")));
    }
    if !field("Chain ID: ").and_then(|c| c.parse::<u64>().ok()).is_some_and(|c| chains.contains(&c)) {
        return Err(reject(codes::CONNECTION, "the sign-in is for a chain OpenSea isn't on here"));
    }
    // A sign-in moves nothing: its nonce and expiry are OpenSea's server's to enforce.
    Ok(())
}

impl AppPolicy for OpenSea {
    fn id(&self) -> &'static str {
        "opensea"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn personal_sign(&self, req: &Request, message: &[u8]) -> Verdict {
        check_siwe(&self.domain, req.account, addresses::CHAINS, message)
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no OpenSea deployment"))?;
        let ctx = self.ctx(&d, req);
        match &req.action {
            Action::Transactions { calls } => {
                let mut insp = Inspection { simulate: true, ..Default::default() };
                insp.expect.spenders.extend(d.conduit_addresses());
                let mut receipts = Receipts::default();
                for call in calls {
                    self.inspect_call(&ctx, &mut insp, &mut receipts, call)?;
                }
                if receipts != Receipts::default() {
                    insp.app_data = serde_json::to_value(&receipts).map_err(|e| reject(codes::MALFORMED, e.to_string()))?;
                }
                Ok(insp)
            }
            Action::TypedData(td) => self.inspect_typed_data(&ctx, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        flows::check(req.account, &insp.expect, sim)?;
        if insp.app_data.is_null() {
            return Ok(());
        }
        let r: Receipts = serde_json::from_value(insp.app_data.clone()).map_err(|e| reject(codes::MALFORMED, e.to_string()))?;
        check_receipts(req.account, &r, sim)
    }
}

/// What the simulation must show on top of the flow checks: a purchase delivers at least one
/// NFT, and every accepted offer whose NFTs left pays its proceeds.
pub fn check_receipts(account: Address, r: &Receipts, sim: &SimulationResult) -> Verdict {
    if !r.buys.is_empty() {
        let got = r.buys.iter().flatten().any(|a| sim.delta(account, *a).is_positive());
        if !got {
            return Err(reject(codes::UNEXPECTED_FLOW, "you'd pay and receive none of the NFTs"));
        }
    }
    let mut owed: BTreeMap<Asset, U256> = BTreeMap::new();
    for s in &r.sells {
        if s.nfts.iter().all(|a| sim.delta(account, *a).is_negative()) {
            *owed.entry(s.currency).or_default() += s.proceeds;
        }
    }
    for (asset, need) in owed {
        let got = sim.delta(account, asset);
        if got < I256::try_from(need).unwrap_or(I256::MAX) {
            return Err(reject(
                codes::UNEXPECTED_FLOW,
                format!("you'd receive {got} of {asset:?} for your NFTs, less than the {need} the offers pay"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
