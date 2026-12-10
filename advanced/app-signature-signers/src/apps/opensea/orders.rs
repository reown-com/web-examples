//! The user's own Seaport orders: listings and offers they sign (EIP-712, one order or a bulk
//! tree), and orders they place inside a transaction (`matchAdvancedOrders`, `validate`), where
//! Seaport needs no signature because the offerer is the caller.
//!
//! An own order is one of three shapes, and anything else is refused:
//!
//! - **Listing**: the offer is NFTs (ERC-721 / ERC-1155 with fixed ids and amounts). The
//!   consideration pays the user in one allowed currency; the other payment items are fees
//!   (marketplace within its cap, creators within theirs, see [`super::pricing`]). An NFT in the
//!   consideration is allowed only as the mirror of an offered NFT, to someone else: that's an
//!   OpenSea private listing (the NFT goes to the named buyer, who still pays the user).
//! - **Offer** (bid): the offer is one allowed ERC-20 (ETH too, inside a transaction). The
//!   consideration gives NFTs (ids or criteria: collection and trait offers) to the user, plus
//!   fees in the offered currency.
//! - **Counter order** (inside a match only): the user's half of a private-listing purchase. It
//!   offers payment and asks for nothing; another order in the same match must send the NFTs to
//!   the user.
//!
//! Common rules: the offerer is the user; no contract orders; the zone is none or OpenSea's;
//! the conduit is none or OpenSea's; the order ends within [`MAX_ORDER_DURATION`].

use {
    super::{
        Ctx,
        seaport::{CONTRACT_ORDER, ERC20, Item, NATIVE, OrderView},
    },
    crate::{
        filters,
        policy::{Rejection, codes},
        simulate::Asset,
    },
    alloy::primitives::{Address, U256},
    std::collections::BTreeSet,
};

/// OpenSea lets listings and offers last up to 6 months (the default is one month).
pub const MAX_ORDER_DURATION: u64 = 190 * 24 * 3600;

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Listing,
    Offer,
    Counter,
}

/// What an accepted own order lets go of, and what it expects back.
#[derive(Debug, Clone)]
pub struct OwnOrder {
    pub shape: Shape,
    /// The most the user may lose per asset if the order is filled (offer items, at their
    /// largest amount).
    pub outflow: Vec<(Asset, U256)>,
    /// NFTs (collection) the user receives.
    pub nfts_in: Vec<Address>,
    /// For a counter order: what it pays, by currency, for the purchase check in the match.
    pub pays: Option<(Address, U256)>,
}

/// Units of NFTs per collection in `items`.
pub fn lots(items: &[&Item]) -> Vec<(Address, U256)> {
    items.iter().map(|i| (i.token, i.max())).collect()
}

pub fn check_own(ctx: &Ctx<'_>, o: &OrderView, in_tx: bool) -> Result<OwnOrder, Rejection> {
    let d = ctx.d;
    if o.offerer != ctx.account {
        return Err(reject(codes::RECIPIENT, format!("the order's offerer {} isn't you", o.offerer)));
    }
    if o.order_type >= CONTRACT_ORDER {
        return Err(reject("opensea_contract_order", "contract orders aren't signed"));
    }
    if o.zone != Address::ZERO && !d.zones.contains(&o.zone) && !ctx.extra_zones.contains(&o.zone) {
        return Err(reject("opensea_zone", format!("zone {} isn't OpenSea's", o.zone)));
    }
    if !o.conduit_key.is_zero() && !d.conduit_keys().any(|k| k == o.conduit_key) {
        return Err(reject("opensea_conduit", format!("conduit key {} isn't OpenSea's", o.conduit_key)));
    }
    filters::deadline(ctx.now, o.end_time, MAX_ORDER_DURATION, "order end time")?;
    if o.start_time > o.end_time {
        return Err(reject(codes::DEADLINE, "the order starts after it ends"));
    }
    if o.offer.is_empty() {
        return Err(reject("opensea_order_shape", "an order that offers nothing"));
    }
    if o.offer.iter().all(Item::is_nft) {
        return listing(ctx, o);
    }
    if o.offer.iter().all(Item::is_payment) {
        return offer(ctx, o, in_tx);
    }
    Err(reject("opensea_order_shape", "an order mixing NFTs and payment in its offer"))
}

fn one_currency<'a>(items: impl Iterator<Item = &'a Item>) -> Result<Option<Address>, Rejection> {
    let set: BTreeSet<Address> = items.map(Item::currency).collect();
    match set.len() {
        0 => Ok(None),
        1 => Ok(set.into_iter().next()),
        _ => Err(reject("opensea_order_shape", "an order paid in more than one currency")),
    }
}

fn listing(ctx: &Ctx<'_>, o: &OrderView) -> Result<OwnOrder, Rejection> {
    for i in &o.offer {
        if i.is_criteria() {
            return Err(reject(
                "opensea_order_shape",
                "a listing of \"any token\" from a collection (criteria) lets the buyer pick which of your NFTs to take",
            ));
        }
        if i.start != i.end || i.start.is_zero() {
            return Err(reject("opensea_order_shape", "a listed NFT without a fixed amount"));
        }
    }
    let payments: Vec<&Item> = o.consideration.iter().filter(|c| c.is_payment()).collect();
    for c in o.consideration.iter().filter(|c| !c.is_payment()) {
        let recipient = c.recipient.unwrap_or_default();
        let mirrors = o.offer.iter().any(|i| i.kind == c.kind && i.token == c.token && i.id == c.id && i.start == c.start && i.end == c.end);
        if !c.is_nft() {
            return Err(reject("opensea_order_shape", format!("consideration item type {}", c.kind)));
        }
        if recipient == ctx.account {
            return Err(reject("opensea_order_shape", "a listing that asks for NFTs in return (a swap) isn't signed"));
        }
        if !mirrors {
            return Err(reject(
                codes::RECIPIENT,
                format!("the order sends an NFT you don't list to {recipient}"),
            ));
        }
    }
    let currency = one_currency(payments.iter().copied())?
        .ok_or_else(|| reject("opensea_price_below_floor", "a listing that pays you nothing"))?;
    ctx.check_currency(currency)?;
    let (mut to_you, mut fees) = (U256::ZERO, Vec::new());
    for p in &payments {
        let r = p.recipient.unwrap_or_default();
        if r == ctx.account {
            to_you += p.min();
        } else {
            fees.push((r, p.max()));
        }
    }
    if to_you.is_zero() {
        return Err(reject(codes::RECIPIENT, "none of the listing's payment goes to you"));
    }
    let gross = fees.iter().fold(to_you, |a, (_, f)| a + *f);
    let offered: Vec<&Item> = o.offer.iter().collect();
    let collections: BTreeSet<Address> = offered.iter().map(|i| i.token).collect();
    ctx.prices.check_fees(ctx.d.chain_id, &collections, gross, &fees)?;
    ctx.prices.check_sale(ctx.d.chain_id, &lots(&offered), ctx.is_base(currency), gross)?;
    Ok(OwnOrder {
        shape: Shape::Listing,
        outflow: o.offer.iter().map(|i| (i.asset(i.id), i.max())).collect(),
        nfts_in: Vec::new(),
        pays: None,
    })
}

fn offer(ctx: &Ctx<'_>, o: &OrderView, in_tx: bool) -> Result<OwnOrder, Rejection> {
    let currency = one_currency(o.offer.iter())?.unwrap_or_default();
    if o.offer.iter().any(|i| i.kind == NATIVE) && !in_tx {
        return Err(reject("opensea_order_shape", "a signed offer of the native token can't be filled"));
    }
    if o.offer.iter().any(|i| i.kind != ERC20 && i.kind != NATIVE) {
        return Err(reject("opensea_order_shape", "an offer of something other than a currency"));
    }
    ctx.check_currency(currency)?;
    let offered = o.offer.iter().fold(U256::ZERO, |a, i| a + i.max());
    let outflow = vec![(o.offer[0].asset(U256::ZERO), offered)];
    let nfts: Vec<&Item> = o.consideration.iter().filter(|c| c.is_nft()).collect();
    let mut fees = Vec::new();
    for c in &o.consideration {
        let r = c.recipient.unwrap_or_default();
        if c.is_nft() {
            if r != ctx.account {
                return Err(reject(codes::RECIPIENT, format!("the offer's NFT goes to {r}, not you")));
            }
        } else if c.is_payment() {
            if c.currency() != currency {
                return Err(reject("opensea_order_shape", "an offer's fee in another currency"));
            }
            if r == ctx.account {
                return Err(reject("opensea_order_shape", "an offer that pays you back"));
            }
            fees.push((r, c.max()));
        } else {
            return Err(reject("opensea_order_shape", format!("consideration item type {}", c.kind)));
        }
    }
    if nfts.is_empty() {
        if in_tx && fees.is_empty() {
            return Ok(OwnOrder { shape: Shape::Counter, outflow, nfts_in: Vec::new(), pays: Some((currency, offered)) });
        }
        return Err(reject("opensea_order_shape", "an offer that gets you no NFT"));
    }
    let collections: BTreeSet<Address> = nfts.iter().map(|i| i.token).collect();
    ctx.prices.check_fees(ctx.d.chain_id, &collections, offered, &fees)?;
    ctx.prices.check_purchase(ctx.d.chain_id, &lots(&nfts), ctx.is_base(currency), offered)?;
    Ok(OwnOrder { shape: Shape::Offer, outflow, nfts_in: collections.into_iter().collect(), pays: None })
}
