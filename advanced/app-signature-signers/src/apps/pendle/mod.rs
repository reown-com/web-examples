//! Pendle V2: yield tokenization (SY, PT, YT) and its AMM, through Router V4 and the limit order
//! book.
//!
//! What app.pendle.finance asks a wallet for, and how each is checked:
//!
//! | Request | Rules |
//! |---|---|
//! | Router swaps: token/SY to PT or YT and back (`swapExact*`, `*Simple`) | market listed; receiver is you; outputs bounded by a non-zero minimum; `TokenInput` / `TokenOutput` and any nested aggregator call decoded and bound ([`swap`]); limit-order fills only through Pendle's limit router, for the market's YT |
//! | Router liquidity: add/remove, single or dual, zap keeping YT | as above |
//! | Router mint/redeem SY, PT+YT, exit before/after expiry, token-to-token via SY | as above; SY and YT must belong to a listed market |
//! | Claims (`redeemDueInterestAndRewards`, `…V2`) | your own; SYs, YTs and markets listed; swaps decoded |
//! | Batches (`multicall`, `callAndReflect` with Pendle's reflector) | every inner call as above; the reflector keeps nothing |
//! | Limit order (EIP-712 `Order` on Pendle's limit router) | maker and receiver are you; YT listed; no permit; expiry bounded |
//! | Limit router `cancelSingle` / `cancelBatch` / `increaseNonce` | your own orders |
//! | ERC-20 `approve` | spender is the router or the limit router |
//!
//! After simulation: you lose at most what each call declares, you receive at least each
//! declared minimum, the router, PendleSwap, the reflector and the aggregators keep nothing, and
//! only contracts that ran code (markets, SY, aggregators' pools) or Pendle's treasury and
//! PendleSwap's refund receiver gain anything.
//!
//! Configuration: `PENDLE_EXTRA_MARKETS`, markets listed after `markets.rs` was generated, as
//! `market:pt:yt:sy` separated by commas (chain-agnostic: they're accepted on every chain);
//! `PENDLE_MAX_ORDER_DAYS`, how long a limit order may stay valid (default 180).

pub mod addresses;
pub mod markets;
pub mod router;
pub mod swap;

use {
    crate::{
        filters::{
            self, tokens,
            typed_data::{self, field_address, field_u256},
        },
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::{Book, LIMIT_ROUTER, PENDLE_SWAP, REFLECTOR, REFUND_RECEIVER, ROUTER},
    alloy::{
        primitives::{Address, I256, U256},
        sol_types::SolCall,
    },
    markets::Market,
    serde_json::Value,
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
    swap::{IPLimitRouter, reject},
};


const ORDER_TYPE: &[(&str, &str)] = &[
    ("salt", "uint256"),
    ("expiry", "uint256"),
    ("nonce", "uint256"),
    ("orderType", "uint8"),
    ("token", "address"),
    ("YT", "address"),
    ("maker", "address"),
    ("receiver", "address"),
    ("makingAmount", "uint256"),
    ("lnImpliedRate", "uint256"),
    ("failSafeRate", "uint256"),
    ("permit", "bytes"),
];

const MINIMUMS: &str = "pendle_minimums";

pub struct Pendle {
    pub book: Book,
    pub max_order_seconds: u64,
}

fn parse_extra_markets(s: &str) -> anyhow::Result<Vec<Market>> {
    let mut v = Vec::new();
    for entry in s.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let parts: Vec<Address> = entry.split(':').map(Address::from_str).collect::<Result<_, _>>()?;
        let [market, pt, yt, sy] = parts[..] else {
            anyhow::bail!("PENDLE_EXTRA_MARKETS: {entry} isn't market:pt:yt:sy");
        };
        for chain_id in addresses::CHAINS {
            v.push(Market { chain_id: *chain_id, market, pt, yt, sy });
        }
    }
    Ok(v)
}

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    let extra = parse_extra_markets(&std::env::var("PENDLE_EXTRA_MARKETS").unwrap_or_default())?;
    let days: u64 = std::env::var("PENDLE_MAX_ORDER_DAYS").ok().map(|v| v.parse()).transpose()?.unwrap_or(180);
    Ok(Arc::new(Pendle { book: Book { extra }, max_order_seconds: days * 86_400 }))
}

fn decode<C: SolCall>(data: &[u8]) -> Result<C, Rejection> {
    let c = C::abi_decode(data).map_err(|e| reject(codes::MALFORMED, format!("calldata: {e}")))?;
    if c.abi_encode() != data {
        return Err(reject(codes::MALFORMED, "calldata isn't in canonical form"));
    }
    Ok(c)
}

impl Pendle {
    fn check_order_fields(&self, req: &Request, maker: Address, receiver: Address, yt: Address, permit_empty: bool) -> Verdict {
        if maker != req.account || receiver != req.account {
            return Err(reject(codes::RECIPIENT, "an order whose maker or receiver isn't you"));
        }
        if self.book.by_yt(req.chain_id, yt).is_none() {
            return Err(reject("pendle_unknown_market", format!("{yt} isn't a Pendle YT")));
        }
        if !permit_empty {
            return Err(reject(codes::TYPED_DATA, "an order carrying a token permit"));
        }
        Ok(())
    }

    fn inspect_order(&self, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        typed_data::check_domain(td, req.chain_id, &[LIMIT_ROUTER])?;
        let dom = &td.typed.domain;
        if dom.name.as_deref() != Some("Pendle Limit Order Protocol") || dom.version.as_deref() != Some("1") {
            return Err(reject(codes::TYPED_DATA, "not the Pendle limit order domain"));
        }
        let declared: Vec<(&str, &str)> = td.raw["types"]["Order"]
            .as_array()
            .ok_or_else(|| reject(codes::TYPED_DATA, "no Order type"))?
            .iter()
            .map(|f| (f["name"].as_str().unwrap_or(""), f["type"].as_str().unwrap_or("")))
            .collect();
        if declared != ORDER_TYPE {
            return Err(reject(codes::TYPED_DATA, "the Order type isn't Pendle's"));
        }
        let m = td.message();
        let permit = m["permit"].as_str().unwrap_or("?");
        self.check_order_fields(req, field_address(m, "maker")?, field_address(m, "receiver")?, field_address(m, "YT")?, permit == "0x" || permit.is_empty())?;
        filters::deadline(req.now, field_u256(m, "expiry")?, self.max_order_seconds, "order expiry")?;
        let kind = field_u256(m, "orderType")?;
        if kind > U256::from(3) || field_u256(m, "makingAmount")?.is_zero() {
            return Err(reject(codes::TYPED_DATA, "an order type or amount Pendle doesn't use"));
        }
        let mut insp = Inspection::default();
        insp.note(format!(
            "Pendle limit order {} of {} {}",
            ["SY for PT", "PT for SY", "SY for YT", "YT for SY"][kind.to::<usize>()],
            field_u256(m, "makingAmount")?,
            field_address(m, "token")?
        ));
        Ok(insp)
    }

    fn limit_router_call(&self, req: &Request, call: &Call, insp: &mut Inspection) -> Verdict {
        filters::no_value(call)?;
        let sel = call.selector();
        let orders = if sel == Some(IPLimitRouter::cancelSingleCall::SELECTOR) {
            vec![decode::<IPLimitRouter::cancelSingleCall>(&call.data)?.order]
        } else if sel == Some(IPLimitRouter::cancelBatchCall::SELECTOR) {
            decode::<IPLimitRouter::cancelBatchCall>(&call.data)?.orders
        } else if sel == Some(IPLimitRouter::increaseNonceCall::SELECTOR) {
            decode::<IPLimitRouter::increaseNonceCall>(&call.data)?;
            insp.note("cancel all your Pendle limit orders");
            return Ok(());
        } else {
            return Err(reject(codes::SELECTOR, "only cancelling orders is sent to the limit router from a wallet"));
        };
        for o in &orders {
            if o.maker != req.account {
                return Err(reject(codes::RECIPIENT, "cancels someone else's order"));
            }
        }
        insp.note(format!("cancel {} Pendle limit order(s)", orders.len()));
        Ok(())
    }
}

impl AppPolicy for Pendle {
    fn id(&self) -> &'static str {
        "pendle"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Pendle deployment"))?;
        let calls = match &req.action {
            Action::Transactions { calls } => calls,
            Action::TypedData(td) => return self.inspect_order(req, td),
            _ => return Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        };
        let mut insp = Inspection { simulate: true, ..Default::default() };
        insp.expect.counterparties.extend([d.treasury, REFUND_RECEIVER]);
        insp.expect.transit.extend([ROUTER, PENDLE_SWAP, REFLECTOR, LIMIT_ROUTER]);
        insp.expect.transit.extend([addresses::KYBERSWAP, addresses::ONE_INCH_V6, addresses::ZEROX_ALLOWANCE_HOLDER]);
        insp.expect.spenders.extend([ROUTER, LIMIT_ROUTER]);
        let cx = router::Cx { chain_id: req.chain_id, account: req.account, wrapped_native: d.wrapped_native, book: &self.book };
        let mut mins: Vec<(Asset, U256)> = Vec::new();
        for call in calls {
            if call.to == ROUTER {
                let fx = router::check(&cx, &call.data, router::Mode::Direct)?;
                if call.value != fx.native_in {
                    return Err(reject(codes::VALUE, format!("value {} isn't the native input {}", call.value, fx.native_in)));
                }
                for (a, cap) in fx.spend {
                    insp.expect.allow_outflow(a, cap);
                }
                mins.extend(fx.mins);
                for n in fx.notes {
                    insp.note(n);
                }
            } else if call.to == LIMIT_ROUTER {
                self.limit_router_call(req, call, &mut insp)?;
            } else {
                let spenders: BTreeSet<Address> = [ROUTER, LIMIT_ROUTER].into();
                match tokens::check_approval(call, &spenders)? {
                    Some(_) => insp.note(format!("approve {} for Pendle", call.to)),
                    None => {
                        return Err(reject(codes::CONTRACT, format!("{} isn't Pendle's router, and the call isn't an approval", call.to)));
                    }
                }
            }
        }
        let m: Vec<_> = mins.iter().map(|(a, v)| serde_json::json!([a, v.to_string()])).collect();
        insp.app_data = serde_json::json!({ MINIMUMS: m });
        Ok(insp)
    }

    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        // Markets, SY contracts, aggregators' pools and RFQ makers, and the makers of limit orders
        // filled along the way, aren't named in the calldata. Anyone who trades with the route
        // (ran code, or gave up an asset in exchange) may gain; transit contracts keep nothing,
        // nobody else (other than the treasury and refund receiver) gains, and you get at least
        // every minimum.
        let mut expect = insp.expect.clone();
        let mut traders: BTreeSet<Address> = sim.calls.iter().map(|c| c.to).collect();
        traders.extend(
            sim.deltas.iter().filter(|(_, d)| d.values().any(|v| v.is_negative())).map(|(a, _)| *a),
        );
        expect.counterparties.extend(traders.into_iter().filter(|a| !expect.transit.contains(a) && *a != req.account));
        filters::flows::check(req.account, &expect, sim)?;
        let mins = insp.app_data.get(MINIMUMS).and_then(Value::as_array).cloned().unwrap_or_default();
        for m in mins {
            let asset: Asset = serde_json::from_value(m[0].clone()).map_err(|_| reject(codes::MALFORMED, "minimum asset"))?;
            let min = I256::from_str(m[1].as_str().unwrap_or("")).map_err(|_| reject(codes::MALFORMED, "minimum"))?;
            let got = sim.delta(req.account, asset);
            if got < min {
                return Err(reject(codes::UNEXPECTED_FLOW, format!("you'd receive {got} of {asset:?}, less than the {min} promised")));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
