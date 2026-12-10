//! Seaport transactions: buying listings, accepting offers, matching, cancelling.
//!
//! Every order in the call is decoded into an [`OrderView`] and classified:
//!
//! - **Someone else's listing** (offer: NFTs). The user pays its consideration: each payment
//!   item caps what the user may lose of that currency, and the NFTs come to the user (the
//!   `recipient` argument is the user or zero). A listing that also asks for an NFT is refused.
//! - **Someone else's offer** (offer: an ERC-20). The user gives the NFTs in its consideration
//!   (ids from the criteria resolvers for collection and trait offers) and pays the fee items out
//!   of what they receive. What's left for the user must be fair: fees capped, gross not far
//!   below the floor ([`super::pricing`]).
//! - **The user's own order** (offerer = the caller, no signature needed): only inside
//!   `matchOrders` / `matchAdvancedOrders` (OpenSea's accept-offer and private-listing flows) and
//!   `validate`, checked exactly like a signed one ([`super::orders::check_own`]).
//!
//! Then the simulation must show the user received what was paid for (see
//! [`super::OpenSea::evaluate`]).

use {
    super::{
        Ctx,
        orders::{self, Shape},
        seaport::{
            AdvancedOrder, CriteriaResolver, ISeaport, Item, NATIVE, OrderView,
        },
    },
    crate::{
        filters,
        policy::{Inspection, Rejection, Verdict, codes},
        request::Call,
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, B256, U256},
        sol_types::SolCall,
    },
    serde::{Deserialize, Serialize},
    std::collections::BTreeSet,
};

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// What only the simulation can confirm, handed from `inspect` to `evaluate`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipts {
    /// Per bought listing: the NFTs it offers. The user must receive at least one NFT overall
    /// (`fulfillAvailable…` may skip orders that sold meanwhile).
    pub buys: Vec<Vec<Asset>>,
    /// Per accepted offer: the NFTs the user gives, and what the user must net in return if they
    /// all leave.
    pub sells: Vec<Sale>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Sale {
    pub nfts: Vec<Asset>,
    pub currency: Asset,
    pub proceeds: U256,
}

/// One decoded fulfillment call.
struct Fill {
    orders: Vec<OrderView>,
    resolvers: Vec<CriteriaResolver>,
    recipient: Address,
    fulfiller_conduit: B256,
    matching: bool,
}

fn advanced(orders: &[AdvancedOrder]) -> Vec<OrderView> {
    orders
        .iter()
        .map(|o| OrderView::from_parameters(&o.parameters, U256::from(o.numerator), U256::from(o.denominator)))
        .collect()
}

fn full(p: &super::seaport::OrderParameters) -> OrderView {
    OrderView::from_parameters(p, U256::from(1), U256::from(1))
}

fn decode(ctx: &Ctx<'_>, call: &Call) -> Result<Option<Fill>, Rejection> {
    let sel = call.selector().unwrap_or_default();
    let data = &call.data;
    let bad = |e: alloy::sol_types::Error| reject(codes::MALFORMED, format!("Seaport calldata: {e}"));
    let me = ctx.account;
    Ok(Some(match sel {
        s if s == ISeaport::fulfillBasicOrderCall::SELECTOR => {
            let c = ISeaport::fulfillBasicOrderCall::abi_decode(data).map_err(bad)?;
            Fill { orders: vec![OrderView::from_basic(&c.parameters)?], resolvers: vec![], recipient: me, fulfiller_conduit: c.parameters.fulfillerConduitKey, matching: false }
        }
        s if s == ISeaport::fulfillBasicOrder_efficient_6GL6ycCall::SELECTOR => {
            let c = ISeaport::fulfillBasicOrder_efficient_6GL6ycCall::abi_decode(data).map_err(bad)?;
            Fill { orders: vec![OrderView::from_basic(&c.parameters)?], resolvers: vec![], recipient: me, fulfiller_conduit: c.parameters.fulfillerConduitKey, matching: false }
        }
        s if s == ISeaport::fulfillOrderCall::SELECTOR => {
            let c = ISeaport::fulfillOrderCall::abi_decode(data).map_err(bad)?;
            Fill { orders: vec![full(&c.order.parameters)], resolvers: vec![], recipient: me, fulfiller_conduit: c.fulfillerConduitKey, matching: false }
        }
        s if s == ISeaport::fulfillAdvancedOrderCall::SELECTOR => {
            let c = ISeaport::fulfillAdvancedOrderCall::abi_decode(data).map_err(bad)?;
            Fill { orders: advanced(std::slice::from_ref(&c.advancedOrder)), resolvers: c.criteriaResolvers, recipient: c.recipient, fulfiller_conduit: c.fulfillerConduitKey, matching: false }
        }
        s if s == ISeaport::fulfillAvailableOrdersCall::SELECTOR => {
            let c = ISeaport::fulfillAvailableOrdersCall::abi_decode(data).map_err(bad)?;
            Fill { orders: c.orders.iter().map(|o| full(&o.parameters)).collect(), resolvers: vec![], recipient: me, fulfiller_conduit: c.fulfillerConduitKey, matching: false }
        }
        s if s == ISeaport::fulfillAvailableAdvancedOrdersCall::SELECTOR => {
            let c = ISeaport::fulfillAvailableAdvancedOrdersCall::abi_decode(data).map_err(bad)?;
            Fill { orders: advanced(&c.advancedOrders), resolvers: c.criteriaResolvers, recipient: c.recipient, fulfiller_conduit: c.fulfillerConduitKey, matching: false }
        }
        s if s == ISeaport::matchOrdersCall::SELECTOR => {
            let c = ISeaport::matchOrdersCall::abi_decode(data).map_err(bad)?;
            Fill { orders: c.orders.iter().map(|o| full(&o.parameters)).collect(), resolvers: vec![], recipient: me, fulfiller_conduit: B256::ZERO, matching: true }
        }
        s if s == ISeaport::matchAdvancedOrdersCall::SELECTOR => {
            let c = ISeaport::matchAdvancedOrdersCall::abi_decode(data).map_err(bad)?;
            Fill { orders: advanced(&c.orders), resolvers: c.criteriaResolvers, recipient: c.recipient, fulfiller_conduit: B256::ZERO, matching: true }
        }
        _ => return Ok(None),
    }))
}

/// The identifier a criteria item resolves to (`side` 0: offer, 1: consideration).
fn resolve(item: &Item, resolvers: &[CriteriaResolver], order: usize, side: u8, index: usize) -> Result<U256, Rejection> {
    if !item.is_criteria() {
        return Ok(item.id);
    }
    resolvers
        .iter()
        .find(|r| r.orderIndex == U256::from(order) && r.side == side && r.index == U256::from(index))
        .map(|r| r.identifier)
        .ok_or_else(|| reject(codes::MALFORMED, format!("order {order}'s criteria item {index} has no resolver")))
}

/// Inspects one call to Seaport.
pub fn inspect(ctx: &Ctx<'_>, insp: &mut Inspection, receipts: &mut Receipts, call: &Call) -> Verdict {
    let sel = call.selector().unwrap_or_default();
    if sel == ISeaport::incrementCounterCall::SELECTOR {
        insp.note("cancel all your Seaport orders (increment counter)");
        return filters::no_value(call);
    }
    if sel == ISeaport::cancelCall::SELECTOR {
        // Seaport only lets the offerer (or the zone) cancel: harmless for anyone else's order.
        let c = ISeaport::cancelCall::abi_decode(&call.data).map_err(|e| reject(codes::MALFORMED, e.to_string()))?;
        insp.note(format!("cancel {} Seaport orders", c.orders.len()));
        return filters::no_value(call);
    }
    if sel == ISeaport::validateCall::SELECTOR {
        // Validating an order on chain is the same as signing it.
        filters::no_value(call)?;
        let c = ISeaport::validateCall::abi_decode(&call.data).map_err(|e| reject(codes::MALFORMED, e.to_string()))?;
        for o in &c.orders {
            orders::check_own(ctx, &full(&o.parameters), false)?;
        }
        insp.note(format!("validate {} of your orders on chain", c.orders.len()));
        return Ok(());
    }
    let Some(fill) = decode(ctx, call)? else {
        return Err(reject(codes::SELECTOR, format!("selector 0x{} isn't a Seaport call OpenSea makes", alloy::hex::encode(sel))));
    };
    if fill.recipient != Address::ZERO && fill.recipient != ctx.account {
        return Err(reject(codes::RECIPIENT, format!("the NFTs or payment would go to {}, not you", fill.recipient)));
    }
    if !fill.fulfiller_conduit.is_zero() && !ctx.d.conduit_keys().any(|k| k == fill.fulfiller_conduit) {
        return Err(reject("opensea_conduit", format!("fulfiller conduit key {} isn't OpenSea's", fill.fulfiller_conduit)));
    }
    insp.expect.transit.insert(ctx.d.seaport);
    insp.expect.transit.extend(ctx.d.conduit_addresses());
    for o in &fill.orders {
        insp.expect.counterparties.insert(o.offerer);
        insp.expect.counterparties.extend(o.consideration.iter().filter_map(|c| c.recipient));
    }
    // The fulfillment's recipient gets unspent offer items; the zero address means the caller.
    insp.expect.counterparties.remove(&Address::ZERO);
    let native = if fill.matching { matching(ctx, insp, &fill)? } else { fulfilling(ctx, insp, receipts, &fill)? };
    if native > call.value {
        return Err(reject(codes::VALUE, format!("the orders cost {native} wei, the call sends {}", call.value)));
    }
    if !call.value.is_zero() && native.is_zero() {
        return Err(reject(codes::VALUE, "the call sends ETH no order uses"));
    }
    insp.expect.allow_outflow(Asset::Native, call.value.min(native));
    Ok(())
}

/// Buying listings and accepting offers. Returns the native token the orders cost.
fn fulfilling(ctx: &Ctx<'_>, insp: &mut Inspection, receipts: &mut Receipts, fill: &Fill) -> Result<U256, Rejection> {
    let mut native = U256::ZERO;
    for (i, o) in fill.orders.iter().enumerate() {
        if o.offerer == ctx.account {
            return Err(reject("opensea_order_shape", "filling your own order"));
        }
        if o.offer.is_empty() {
            return Err(reject("opensea_order_shape", "an order that offers nothing"));
        }
        if o.offer.iter().all(Item::is_nft) {
            // A listing: the user pays its consideration and receives its NFTs.
            if o.consideration.iter().any(|c| !c.is_payment()) {
                return Err(reject("opensea_order_shape", "a listing that also takes an NFT from you"));
            }
            let currencies: BTreeSet<Address> = o.consideration.iter().map(Item::currency).collect();
            let [currency] = currencies.iter().copied().collect::<Vec<_>>()[..] else {
                return Err(reject("opensea_order_shape", "a listing paid in no or several currencies"));
            };
            ctx.check_currency(currency)?;
            let cost = o.consideration.iter().fold(U256::ZERO, |a, c| a + c.max());
            if currency == Address::ZERO {
                native += cost;
            } else {
                insp.expect.allow_outflow(Asset::Erc20 { token: currency }, cost);
            }
            let mut nfts = Vec::new();
            for (j, item) in o.offer.iter().enumerate() {
                nfts.push(item.asset(resolve(item, &fill.resolvers, i, 0, j)?));
            }
            let offered: Vec<&Item> = o.offer.iter().collect();
            ctx.prices.check_purchase(ctx.d.chain_id, &orders::lots(&offered), ctx.is_base(currency), cost)?;
            insp.note(format!("buy {} NFTs from {} for {cost} of {currency}", nfts.len(), o.offerer));
            receipts.buys.push(nfts);
        } else if o.offer.iter().all(|i| i.kind == super::seaport::ERC20) {
            // An offer: the user gives the NFTs it asks for, and pays its fees out of the offer.
            let currencies: BTreeSet<Address> = o.offer.iter().map(Item::currency).collect();
            let [currency] = currencies.iter().copied().collect::<Vec<_>>()[..] else {
                return Err(reject("opensea_order_shape", "an offer in several currencies"));
            };
            ctx.check_currency(currency)?;
            let gross = o.offer.iter().fold(U256::ZERO, |a, x| a + x.min());
            let (mut nfts, mut given, mut fees) = (Vec::new(), Vec::new(), Vec::new());
            for (j, c) in o.consideration.iter().enumerate() {
                if c.is_nft() {
                    let id = resolve(c, &fill.resolvers, i, 1, j)?;
                    insp.expect.allow_outflow(c.asset(id), c.max());
                    nfts.push(c.asset(id));
                    given.push(c);
                } else if c.kind != NATIVE && c.currency() == currency {
                    fees.push((c.recipient.unwrap_or_default(), c.max()));
                } else {
                    return Err(reject("opensea_order_shape", "an offer asking you for something other than NFTs and its fees"));
                }
            }
            if nfts.is_empty() {
                return Err(reject("opensea_order_shape", "an offer that takes no NFT"));
            }
            let fee_total = fees.iter().fold(U256::ZERO, |a, (_, f)| a + *f);
            insp.expect.allow_outflow(Asset::Erc20 { token: currency }, fee_total);
            let collections: BTreeSet<Address> = given.iter().map(|c| c.token).collect();
            ctx.prices.check_fees(ctx.d.chain_id, &collections, gross, &fees)?;
            ctx.prices.check_sale(ctx.d.chain_id, &orders::lots(&given), ctx.is_base(currency), gross)?;
            let proceeds = gross.saturating_sub(fee_total);
            insp.note(format!("sell {} NFTs to {} for {proceeds} of {currency} after fees", nfts.len(), o.offerer));
            receipts.sells.push(Sale { nfts, currency: Asset::Erc20 { token: currency }, proceeds });
        } else {
            return Err(reject("opensea_order_shape", "an order mixing NFTs and payment in its offer"));
        }
    }
    Ok(native)
}

/// `matchOrders` / `matchAdvancedOrders`: the user's own orders are checked like signed ones,
/// and they alone fund the match. Returns the native token the user's orders offer.
fn matching(ctx: &Ctx<'_>, insp: &mut Inspection, fill: &Fill) -> Result<U256, Rejection> {
    let mut native = U256::ZERO;
    let mut own = 0;
    for o in fill.orders.iter().filter(|o| o.offerer == ctx.account) {
        own += 1;
        let checked = orders::check_own(ctx, o, true)?;
        for (asset, cap) in &checked.outflow {
            if *asset == Asset::Native {
                native += *cap;
            } else {
                insp.expect.allow_outflow(*asset, *cap);
            }
        }
        if checked.shape == Shape::Counter {
            // A private listing: another order in the match must send the NFTs to the user.
            let (currency, pays) = checked.pays.unwrap_or_default();
            let to_you: Vec<&Item> = fill
                .orders
                .iter()
                .filter(|x| x.offerer != ctx.account)
                .flat_map(|x| x.consideration.iter())
                .filter(|c| c.is_nft() && c.recipient == Some(ctx.account))
                .collect();
            if to_you.is_empty() {
                return Err(reject("opensea_order_shape", "you'd pay into a match that sends you no NFT"));
            }
            ctx.prices.check_purchase(ctx.d.chain_id, &orders::lots(&to_you), ctx.is_base(currency), pays)?;
        }
        insp.note(format!("your {:?} order in a match", checked.shape));
    }
    if own == 0 {
        return Err(reject("opensea_order_shape", "a match without your own order"));
    }
    Ok(native)
}
