//! Blur: what blur.io asked a wallet for, and how each is checked.
//!
//! blur.io closed its interface on 2026-11-12 and Blend stopped matching new loans the same day;
//! the contracts still run. So by default this policy signs only what gets users *out*:
//!
//! | Request | Rules |
//! |---|---|
//! | BlurPool `withdraw(amount)` | from your balance, to you (simulated) |
//! | Cancel: V1 `cancelOrder(s)`, `incrementNonce`; V2 `cancelTrades`, `incrementNonce`; Blend `cancelOffer(s)`, `incrementNonce` | no value |
//! | Blend `repay(lien)` | you are the borrower; the NFT comes back to you; you pay at most the debt |
//! | Blend `startAuction`, `seize` (lenders) | you are the lender; seized NFTs come to you |
//! | Revoke: `setApprovalForAll(…, false)`, ERC-20 `approve(…, 0)`, `ExecutionDelegate.revokeApproval()` | always |
//!
//! With `BLUR_TRADING=true` (for a deployment of the archived frontend, or another app on
//! Blur's contracts), trading is signed too:
//!
//! | Request | Rules |
//! |---|---|
//! | BlurPool `deposit()` / `deposit(you)` | |
//! | `setApprovalForAll` to Blur's V1 / V2 delegate, `ExecutionDelegate.grantApproval()` | only those delegates |
//! | V2 `takeAsk`, `takeAskSingle`, `takeAskPool`, `takeAskSinglePool` (buy) | NFTs to you; you pay at most the listings' prices plus the taker fee; price not far above the floor; you receive an NFT (simulation) |
//! | V2 `takeBid`, `takeBidSingle` (sell into bids) | you give only the taker token ids; fees capped; price not far below the floor; you net the proceeds (simulation) |
//! | V1 `Order` (EIP-712): a single listing or collection bid | your order; Blur's matching policy for its side; ETH / WETH listings, BlurPool bids; fees capped; price fair ([`crate::apps::opensea::pricing`]); expiry bounded |
//!
//! Refused always: V1 bulk `Root` and V2 `Order` signatures (their orders are a merkle root the
//! message doesn't reveal, so no price can be checked), Blend `LoanOffer` signatures and new
//! loans (Blend no longer matches them), V1 `execute` fills and Blend's buy-to-borrow paths.
//!
//! Configuration: `BLUR_TRADING`, `BLUR_FEE_RECIPIENTS` and `BLUR_MAX_FEE_BPS` (taker /
//! marketplace fee, default 50), and the price rules (`BLUR_COLLECTIONS`, `BLUR_MIN_PRICE_WEI`,
//! `BLUR_MAX_BELOW_FLOOR_BPS`, `BLUR_MAX_ABOVE_FLOOR_BPS`, `BLUR_REQUIRE_FLOOR`,
//! `BLUR_MAX_CREATOR_FEE_BPS`).

pub mod addresses;
pub mod contracts;

use {
    crate::{
        apps::opensea::{
            check_receipts,
            fills::{Receipts, Sale},
            pricing::{PriceCodes, PriceRules},
        },
        filters::{self, flows, tokens, typed_data},
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::*,
    alloy::{
        primitives::{Address, U256},
        sol_types::SolCall,
    },
    contracts::*,
    serde_json::Value,
    std::{collections::BTreeSet, str::FromStr, sync::Arc},
};

pub const PRICE_CODES: PriceCodes = PriceCodes {
    below_floor: "blur_price_below_floor",
    above_floor: "blur_price_above_floor",
    unpriced: "blur_unpriced",
    fees: "blur_fees",
};

/// Longest a V1 listing or bid may stay valid.
pub const MAX_ORDER_DURATION: u64 = 190 * 24 * 3600;

pub struct Blur {
    pub trading: bool,
    pub prices: PriceRules,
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
    let max_bps = std::env::var("BLUR_MAX_FEE_BPS").ok().map(|v| v.parse()).transpose()?.unwrap_or(50);
    anyhow::ensure!(max_bps <= 500, "BLUR_MAX_FEE_BPS above 5% is refused");
    Ok(Arc::new(Blur {
        trading: std::env::var("BLUR_TRADING").is_ok_and(|v| v == "true" || v == "1"),
        prices: PriceRules::from_env("BLUR", PRICE_CODES, env_addresses("BLUR_FEE_RECIPIENTS")?, max_bps)?,
    }))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

fn closed(what: &str) -> Rejection {
    reject(
        "blur_trading_closed",
        format!("{what}: blur.io closed on 2026-11-12, so only withdrawals, repayments, cancels and revocations are signed"),
    )
}

fn decode<C: SolCall>(call: &Call) -> Result<C, Rejection> {
    C::abi_decode(&call.data).map_err(|e| reject(codes::MALFORMED, format!("{}: {e}", C::SIGNATURE)))
}

fn nft(asset_type: u8, collection: Address, id: U256) -> Result<Asset, Rejection> {
    match asset_type {
        ERC721 => Ok(Asset::Erc721 { token: collection, id }),
        ERC1155 => Ok(Asset::Erc1155 { token: collection, id }),
        t => Err(reject(codes::MALFORMED, format!("asset type {t}"))),
    }
}

impl Blur {
    fn inspect_call(&self, req: &Request, insp: &mut Inspection, r: &mut Receipts, call: &Call) -> Verdict {
        let me = req.account;
        let sel = call.selector().unwrap_or_default();
        let is = |s: [u8; 4]| sel == s;
        match call.to {
            POOL => {
                insp.expect.counterparties.extend([POOL, Address::ZERO]);
                if is(IBlurPool::withdrawCall::SELECTOR) {
                    filters::no_value(call)?;
                    let c: IBlurPool::withdrawCall = decode(call)?;
                    insp.expect.allow_outflow(Asset::Erc20 { token: POOL }, c.amount);
                    insp.note(format!("withdraw {} wei from BlurPool", c.amount));
                    return Ok(());
                }
                if is(IBlurPool::deposit_0Call::SELECTOR) || is(IBlurPool::deposit_1Call::SELECTOR) {
                    if !self.trading {
                        return Err(closed("a BlurPool deposit"));
                    }
                    if is(IBlurPool::deposit_1Call::SELECTOR) {
                        let c: IBlurPool::deposit_1Call = decode(call)?;
                        filters::recipient(me, c.user, &[], "deposit for")?;
                    }
                    insp.expect.allow_outflow(Asset::Native, call.value);
                    insp.note(format!("deposit {} wei into BlurPool", call.value));
                    return Ok(());
                }
                Err(reject(codes::SELECTOR, "a BlurPool call blur.io doesn't make"))
            }
            EXCHANGE_V1 => {
                filters::no_value(call)?;
                if is(IBlurExchange::cancelOrderCall::SELECTOR) || is(IBlurExchange::cancelOrdersCall::SELECTOR) || is(IBlurExchange::incrementNonceCall::SELECTOR) {
                    // Only the order's trader can cancel it: harmless for anyone else's order.
                    insp.note("cancel Blur V1 orders");
                    return Ok(());
                }
                Err(reject(codes::SELECTOR, "Blur V1 fills aren't signed (blur.io used V2 since 2023)"))
            }
            EXCHANGE_V2 => self.inspect_v2(req, insp, r, call),
            BLEND => {
                filters::no_value(call)?;
                if is(IBlend::cancelOfferCall::SELECTOR) || is(IBlend::cancelOffersCall::SELECTOR) || is(IBlend::incrementNonceCall::SELECTOR) {
                    insp.note("cancel Blend loan offers");
                    return Ok(());
                }
                if is(IBlend::repayCall::SELECTOR) {
                    let c: IBlend::repayCall = decode(call)?;
                    let l = &c.lien;
                    if l.borrower != me {
                        return Err(reject(codes::RECIPIENT, format!("repaying {}'s loan: the NFT would go back to them", l.borrower)));
                    }
                    insp.expect.allow_outflow(Asset::Erc20 { token: POOL }, debt_cap(l, req.now));
                    insp.expect.counterparties.extend([l.lender, BLEND]);
                    r.buys.push(vec![Asset::Erc721 { token: l.collection, id: l.tokenId }]);
                    insp.note(format!("repay Blend loan {} and get {} #{} back", c.lienId, l.collection, l.tokenId));
                    return Ok(());
                }
                if is(IBlend::startAuctionCall::SELECTOR) {
                    let c: IBlend::startAuctionCall = decode(call)?;
                    filters::recipient(me, c.lien.lender, &[], "the loan's lender")?;
                    insp.note(format!("call Blend loan {}", c.lienId));
                    return Ok(());
                }
                if is(IBlend::seizeCall::SELECTOR) {
                    let c: IBlend::seizeCall = decode(call)?;
                    for p in &c.lienPointers {
                        filters::recipient(me, p.lien.lender, &[], "the loan's lender")?;
                    }
                    insp.note(format!("seize {} defaulted Blend loans", c.lienPointers.len()));
                    return Ok(());
                }
                Err(closed("a new Blend loan, refinance or buy-to-borrow"))
            }
            DELEGATE_V1 => {
                filters::no_value(call)?;
                if is(IExecutionDelegate::revokeApprovalCall::SELECTOR) {
                    insp.note("revoke the Blur execution delegate");
                    return Ok(());
                }
                if is(IExecutionDelegate::grantApprovalCall::SELECTOR) {
                    return if self.trading { Ok(()) } else { Err(closed("re-enabling the Blur delegate")) };
                }
                Err(reject(codes::SELECTOR, "an ExecutionDelegate call users don't make"))
            }
            _ => {
                let spenders: BTreeSet<Address> = if self.trading { [DELEGATE_V1, DELEGATE_V2].into() } else { BTreeSet::new() };
                match tokens::check_approval(call, &spenders) {
                    Ok(Some(a)) => {
                        insp.note(format!("approval {a:?}"));
                        Ok(())
                    }
                    Ok(None) => Err(reject(codes::CONTRACT, format!("{} isn't a Blur contract, and the call isn't an approval", call.to))),
                    Err(e) if !self.trading && [DELEGATE_V1, DELEGATE_V2].contains(&tokens::decode_approval(call).map(|a| a.spender()).unwrap_or_default()) => {
                        Err(closed(&format!("approving Blur's delegate ({})", e.reason)))
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    fn inspect_v2(&self, req: &Request, insp: &mut Inspection, r: &mut Receipts, call: &Call) -> Verdict {
        let sel = call.selector().unwrap_or_default();
        if sel == IBlurExchangeV2::cancelTradesCall::SELECTOR || sel == IBlurExchangeV2::incrementNonceCall::SELECTOR {
            filters::no_value(call)?;
            insp.note("cancel Blur V2 orders");
            return Ok(());
        }
        if !self.trading {
            return Err(closed("a Blur V2 trade"));
        }
        type Ask = (Vec<OrderV2>, Vec<Exchange>, FeeRate, Address, U256);
        let ask: Option<Ask> = match sel {
            s if s == IBlurExchangeV2::takeAskCall::SELECTOR => {
                let c: IBlurExchangeV2::takeAskCall = decode(call)?;
                Some((c.inputs.orders, c.inputs.exchanges, c.inputs.takerFee, c.inputs.tokenRecipient, U256::ZERO))
            }
            s if s == IBlurExchangeV2::takeAskPoolCall::SELECTOR => {
                let c: IBlurExchangeV2::takeAskPoolCall = decode(call)?;
                Some((c.inputs.orders, c.inputs.exchanges, c.inputs.takerFee, c.inputs.tokenRecipient, c.amountToWithdraw))
            }
            s if s == IBlurExchangeV2::takeAskSingleCall::SELECTOR => {
                let c: IBlurExchangeV2::takeAskSingleCall = decode(call)?;
                let i = c.inputs;
                Some((vec![i.order], vec![Exchange { index: U256::ZERO, ..i.exchange }], i.takerFee, i.tokenRecipient, U256::ZERO))
            }
            s if s == IBlurExchangeV2::takeAskSinglePoolCall::SELECTOR => {
                let c: IBlurExchangeV2::takeAskSinglePoolCall = decode(call)?;
                let i = c.inputs;
                Some((vec![i.order], vec![Exchange { index: U256::ZERO, ..i.exchange }], i.takerFee, i.tokenRecipient, c.amountToWithdraw))
            }
            _ => None,
        };
        if let Some((orders, exchanges, taker_fee, recipient, from_pool)) = ask {
            return self.take_ask(req, insp, r, call, &orders, &exchanges, &taker_fee, recipient, from_pool);
        }
        let bid: (Vec<OrderV2>, Vec<Exchange>, FeeRate) = match sel {
            s if s == IBlurExchangeV2::takeBidCall::SELECTOR => {
                let c: IBlurExchangeV2::takeBidCall = decode(call)?;
                (c.inputs.orders, c.inputs.exchanges, c.inputs.takerFee)
            }
            s if s == IBlurExchangeV2::takeBidSingleCall::SELECTOR => {
                let c: IBlurExchangeV2::takeBidSingleCall = decode(call)?;
                let i = c.inputs;
                (vec![i.order], vec![Exchange { index: U256::ZERO, ..i.exchange }], i.takerFee)
            }
            _ => return Err(reject(codes::SELECTOR, "a Blur V2 call blur.io doesn't make")),
        };
        filters::no_value(call)?;
        self.take_bid(req, insp, r, &bid.0, &bid.1, &bid.2)
    }

    fn taker_fee(&self, fee: &FeeRate) -> Verdict {
        if fee.rate == 0 {
            return Ok(());
        }
        if !self.prices.marketplace_fee_recipients.contains(&fee.recipient) || u32::from(fee.rate) > self.prices.marketplace_max_bps {
            return Err(reject(
                "blur_fees",
                format!("a taker fee of {} bps to {} isn't Blur's", fee.rate, fee.recipient),
            ));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn take_ask(
        &self,
        req: &Request,
        insp: &mut Inspection,
        r: &mut Receipts,
        call: &Call,
        orders: &[OrderV2],
        exchanges: &[Exchange],
        taker_fee: &FeeRate,
        recipient: Address,
        from_pool: U256,
    ) -> Verdict {
        filters::recipient(req.account, recipient, &[], "the NFTs' recipient")?;
        self.taker_fee(taker_fee)?;
        let mut cost = U256::ZERO;
        let mut nfts = Vec::new();
        for e in exchanges {
            let o = orders
                .get(usize::try_from(e.index).unwrap_or(usize::MAX))
                .ok_or_else(|| reject(codes::MALFORMED, "an exchange for a missing order"))?;
            let price = e.listing.price.saturating_mul(e.taker.amount);
            self.prices.check_purchase(1, &[(o.collection, e.taker.amount)], true, price)?;
            cost += price;
            nfts.push(nft(o.assetType, o.collection, e.listing.tokenId)?);
            insp.expect.counterparties.insert(o.trader);
            insp.expect.counterparties.insert(o.makerFee.recipient);
        }
        cost += cost * U256::from(taker_fee.rate) / U256::from(10_000);
        insp.expect.counterparties.extend([taker_fee.recipient, POOL, Address::ZERO]);
        insp.expect.transit.extend([EXCHANGE_V2, DELEGATE_V2]);
        if call.value > cost {
            return Err(reject(codes::VALUE, format!("the call sends {} wei for {cost} of listings", call.value)));
        }
        insp.expect.allow_outflow(Asset::Native, call.value);
        if !from_pool.is_zero() {
            insp.expect.allow_outflow(Asset::Erc20 { token: POOL }, from_pool.min(cost));
        }
        insp.note(format!("buy {} NFTs on Blur for at most {cost} wei", nfts.len()));
        r.buys.push(nfts);
        Ok(())
    }

    fn take_bid(&self, req: &Request, insp: &mut Inspection, r: &mut Receipts, orders: &[OrderV2], exchanges: &[Exchange], taker_fee: &FeeRate) -> Verdict {
        self.taker_fee(taker_fee)?;
        for e in exchanges {
            let o = orders
                .get(usize::try_from(e.index).unwrap_or(usize::MAX))
                .ok_or_else(|| reject(codes::MALFORMED, "an exchange for a missing order"))?;
            if o.trader == req.account {
                return Err(reject("blur_order_shape", "taking your own bid"));
            }
            let gross = e.listing.price.saturating_mul(e.taker.amount);
            let fee = |rate: u16| gross * U256::from(rate) / U256::from(10_000);
            let fees = [(o.makerFee.recipient, fee(o.makerFee.rate)), (taker_fee.recipient, fee(taker_fee.rate))];
            self.prices.check_fees(1, &[o.collection].into(), gross, &fees)?;
            self.prices.check_sale(1, &[(o.collection, e.taker.amount)], true, gross)?;
            let asset = nft(o.assetType, o.collection, e.taker.tokenId)?;
            insp.expect.allow_outflow(asset, e.taker.amount);
            insp.expect.counterparties.extend([o.trader, o.makerFee.recipient, taker_fee.recipient]);
            // Blur's protocol fee is set on chain by governance: leave room for up to the
            // marketplace cap.
            let protocol = gross * U256::from(self.prices.marketplace_max_bps) / U256::from(10_000);
            let proceeds = gross.saturating_sub(fees[0].1 + fees[1].1 + protocol);
            r.sells.push(Sale { nfts: vec![asset], currency: Asset::Erc20 { token: POOL }, proceeds });
        }
        insp.expect.transit.extend([EXCHANGE_V2, DELEGATE_V2]);
        insp.note(format!("sell {} NFTs into Blur bids", exchanges.len()));
        Ok(())
    }

    fn inspect_typed_data(&self, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
        if !self.trading {
            return Err(closed(&format!("signing a Blur {}", td.primary_type())));
        }
        let vc = td.verifying_contract();
        match (vc, td.primary_type()) {
            (Some(BLEND), _) => Err(reject("blur_blend_closed", "Blend no longer matches loans: loan offers aren't signed")),
            (Some(EXCHANGE_V2), _) => Err(reject(
                "blur_hidden_listings",
                "a Blur V2 order signs a merkle root of listings the message doesn't show: their prices can't be checked",
            )),
            (Some(EXCHANGE_V1), "Root") => Err(reject(
                "blur_hidden_listings",
                "a Blur bulk signature signs a merkle root of orders the message doesn't show: their prices can't be checked",
            )),
            (Some(EXCHANGE_V1), "Order") => {
                typed_data::check_domain(td, req.chain_id, &[EXCHANGE_V1])?;
                let d = &td.typed.domain;
                if d.name.as_deref() != Some(DOMAIN_NAME) || d.version.as_deref() != Some(DOMAIN_VERSION) {
                    return Err(reject(codes::TYPED_DATA, "the domain isn't Blur Exchange 1.0's"));
                }
                check_v1_types(&td.raw)?;
                let mut insp = Inspection::default();
                insp.note(self.check_v1_order(req, td.message())?);
                Ok(insp)
            }
            (_, other) => Err(reject(codes::TYPED_DATA, format!("Blur never asks to sign {other} for {vc:?}"))),
        }
    }

    fn check_v1_order(&self, req: &Request, m: &Value) -> Result<String, Rejection> {
        use typed_data::{field_address, field_array, field_u256};
        let trader = field_address(m, "trader")?;
        filters::recipient(req.account, trader, &[], "the order's trader")?;
        let side = field_u256(m, "side")?;
        let policy = field_address(m, "matchingPolicy")?;
        let collection = field_address(m, "collection")?;
        let amount = field_u256(m, "amount")?;
        let payment = field_address(m, "paymentToken")?;
        let price = field_u256(m, "price")?;
        filters::deadline(req.now, field_u256(m, "expirationTime")?, MAX_ORDER_DURATION, "order expiration")?;
        if field_u256(m, "listingTime")? > U256::from(req.now + 24 * 3600) {
            return Err(reject(codes::DEADLINE, "the order starts more than a day from now"));
        }
        let extra = m.get("extraParams").and_then(Value::as_str).unwrap_or("0x");
        if extra != "0x" && extra != "0x01" {
            return Err(reject("blur_order_shape", "extraParams other than the oracle flag"));
        }
        if amount != U256::from(1) {
            return Err(reject("blur_order_shape", "Blur's V1 policies trade one ERC-721 at a time"));
        }
        let mut fees = Vec::new();
        for f in field_array(m, "fees")? {
            fees.push((field_address(f, "recipient")?, price * field_u256(f, "rate")? / U256::from(10_000)));
        }
        if side == U256::from(SELL) {
            if policy != SELL_POLICY {
                return Err(reject("blur_order_shape", format!("matching policy {policy} isn't Blur's listing policy")));
            }
            if payment != Address::ZERO && payment != WETH {
                return Err(reject("blur_currency", format!("a listing paid in {payment}")));
            }
            self.prices.check_fees(1, &[collection].into(), price, &fees)?;
            self.prices.check_sale(1, &[(collection, amount)], true, price)?;
            Ok(format!("list {collection} for {price} wei"))
        } else if side == U256::from(BUY) {
            if policy != BID_POLICY {
                return Err(reject("blur_order_shape", format!("matching policy {policy} isn't Blur's bid policy")));
            }
            if payment != POOL {
                return Err(reject("blur_currency", "a bid not paid from BlurPool"));
            }
            self.prices.check_purchase(1, &[(collection, amount)], true, price)?;
            Ok(format!("bid {price} wei on {collection}"))
        } else {
            Err(reject(codes::MALFORMED, format!("side {side}")))
        }
    }
}

/// Blend's debt grows continuously at `rate` bps a year (`CalculationHelpers.computeCurrentDebt`).
/// The cap is that, with 1% slack, from the loan's start to a day after now.
pub fn debt_cap(l: &Lien, now: u64) -> U256 {
    let years = (now + 86_400).saturating_sub(l.startTime.saturating_to::<u64>()) as f64 / (365.0 * 86_400.0);
    let rate = l.rate.saturating_to::<u64>() as f64 / 10_000.0;
    let factor = ((rate * years).exp() * 1.01 * 1e6) as u128;
    l.amount.saturating_mul(U256::from(factor)) / U256::from(1_000_000u64)
}

/// Blur V1's EIP-712 types (`ORDER_TYPEHASH`, `FEE_TYPEHASH` in BlurExchange's EIP712.sol).
fn check_v1_types(raw: &Value) -> Verdict {
    let want: &[(&str, &[(&str, &str)])] = &[
        (
            "Order",
            &[
                ("trader", "address"),
                ("side", "uint8"),
                ("matchingPolicy", "address"),
                ("collection", "address"),
                ("tokenId", "uint256"),
                ("amount", "uint256"),
                ("paymentToken", "address"),
                ("price", "uint256"),
                ("listingTime", "uint256"),
                ("expirationTime", "uint256"),
                ("fees", "Fee[]"),
                ("salt", "uint256"),
                ("extraParams", "bytes"),
                ("nonce", "uint256"),
            ],
        ),
        ("Fee", &[("rate", "uint16"), ("recipient", "address")]),
    ];
    for (name, fields) in want {
        let ok = raw["types"][*name].as_array().is_some_and(|d| {
            d.len() == fields.len() && d.iter().zip(fields.iter()).all(|(d, (n, t))| d["name"] == *n && d["type"] == *t)
        });
        if !ok {
            return Err(reject(codes::TYPED_DATA, format!("{name} isn't Blur's {name}")));
        }
    }
    Ok(())
}

impl AppPolicy for Blur {
    fn id(&self) -> &'static str {
        "blur"
    }

    fn chains(&self) -> Vec<u64> {
        CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        match &req.action {
            Action::Transactions { calls } => {
                let mut insp = Inspection { simulate: true, ..Default::default() };
                if self.trading {
                    insp.expect.spenders.extend([DELEGATE_V1, DELEGATE_V2]);
                }
                let mut receipts = Receipts::default();
                for call in calls {
                    self.inspect_call(req, &mut insp, &mut receipts, call)?;
                }
                if receipts != Receipts::default() {
                    insp.app_data = serde_json::to_value(&receipts).map_err(|e| reject(codes::MALFORMED, e.to_string()))?;
                }
                Ok(insp)
            }
            Action::TypedData(td) => self.inspect_typed_data(req, td),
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

#[cfg(test)]
mod tests;
