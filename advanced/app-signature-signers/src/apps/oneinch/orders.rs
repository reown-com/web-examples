//! Limit Order Protocol v4 orders: 1inch limit orders, Fusion (intent swaps) and Fusion+
//! (cross-chain swaps). All three are the same EIP-712 struct, signed for the router:
//!
//! ```text
//! Order(uint256 salt,address maker,address receiver,address makerAsset,address takerAsset,
//!       uint256 makingAmount,uint256 takingAmount,uint256 makerTraits)
//! ```
//!
//! with domain `{ name: "1inch Aggregation Router", version: "6", chainId, verifyingContract:
//! router }` (https://github.com/1inch/limit-order-protocol, `OrderLib.sol`, and
//! `@1inch/limit-order-sdk`). `makerTraits` packs the flags and limits below
//! (`MakerTraitsLib.sol`).
//!
//! What an order doesn't show: when bit 249 (`HAS_EXTENSION`) is set, the order is bound to an
//! extension by the low 160 bits of `salt` (`keccak256(extension)`), and the extension is not part
//! of the signed message. Fusion and Fusion+ orders always have one: it holds the auction (the
//! taking-amount getter), the resolver whitelist, fees, the real receiver when fees are taken,
//! and, for Fusion+, the destination chain and token. See `guarantees/oneinch.md`.
//!
//! Orders that sell the native token are created on-chain by `NativeOrderFactory.create(order)`,
//! with the same order struct; [`check`] applies to both.

#![allow(missing_docs)]

use {
    super::{
        Config,
        addresses::{EXTENSION_RECEIVERS, TRUE_ERC20},
    },
    crate::{
        filters::{self, typed_data},
        policy::{Rejection, Verdict, codes},
        request::TypedDataRequest,
    },
    alloy::{
        primitives::{Address, U256},
        sol,
    },
};

sol! {
    /// `IOrderMixin.Order`, with 1inch's `Address` / `MakerTraits` types as their `uint256`.
    struct Order {
        uint256 salt;
        uint256 maker;
        uint256 receiver;
        uint256 makerAsset;
        uint256 takerAsset;
        uint256 makingAmount;
        uint256 takingAmount;
        uint256 makerTraits;
    }

    interface INativeOrderFactory {
        function create(Order makerOrder) external payable returns (address clone);
    }
}

/// The EIP-712 field list of `Order`, in order.
pub const ORDER_FIELDS: &[(&str, &str)] = &[
    ("salt", "uint256"),
    ("maker", "address"),
    ("receiver", "address"),
    ("makerAsset", "address"),
    ("takerAsset", "address"),
    ("makingAmount", "uint256"),
    ("takingAmount", "uint256"),
    ("makerTraits", "uint256"),
];

pub const DOMAIN_NAME: &str = "1inch Aggregation Router";
pub const DOMAIN_VERSION: &str = "6";

/// Longest a Fusion / Fusion+ order (an order with an extension) may stay valid. The SDKs set
/// the expiration to the auction's end plus a few seconds; auctions last minutes.
pub const MAX_EXTENSION_ORDER: u64 = 24 * 3600;
/// Longest a plain limit order may stay valid (the interface's longest expiry is a year).
pub const MAX_LIMIT_ORDER: u64 = 366 * 24 * 3600;

const EXPIRATION_OFFSET: usize = 80;
const PRE_INTERACTION_CALL_FLAG: usize = 252;
const POST_INTERACTION_CALL_FLAG: usize = 251;
const HAS_EXTENSION_FLAG: usize = 249;

/// `MakerTraits`, decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MakerTraits(pub U256);

impl MakerTraits {
    pub fn expiration(self) -> u64 {
        ((self.0 >> EXPIRATION_OFFSET) & U256::from((1u64 << 40) - 1)).to::<u64>()
    }
    pub fn has_extension(self) -> bool {
        self.0.bit(HAS_EXTENSION_FLAG)
    }
    pub fn pre_interaction(self) -> bool {
        self.0.bit(PRE_INTERACTION_CALL_FLAG)
    }
    pub fn post_interaction(self) -> bool {
        self.0.bit(POST_INTERACTION_CALL_FLAG)
    }
}

/// An order, with the addresses unpacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderInfo {
    pub salt: U256,
    pub maker: Address,
    pub receiver: Address,
    pub maker_asset: Address,
    pub taker_asset: Address,
    pub making_amount: U256,
    pub taking_amount: U256,
    pub traits: MakerTraits,
}

fn addr(w: U256) -> Address {
    Address::from_word(w.into())
}

impl From<&Order> for OrderInfo {
    fn from(o: &Order) -> Self {
        Self {
            salt: o.salt,
            maker: addr(o.maker),
            receiver: addr(o.receiver),
            maker_asset: addr(o.makerAsset),
            taker_asset: addr(o.takerAsset),
            making_amount: o.makingAmount,
            taking_amount: o.takingAmount,
            traits: MakerTraits(o.makerTraits),
        }
    }
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// The order in `td`, if `td` is a 1inch order; an error if it claims to be one and isn't
/// exactly the struct the router hashes.
pub fn from_typed_data(td: &TypedDataRequest) -> Result<Option<OrderInfo>, Rejection> {
    if td.primary_type() != "Order" {
        return Ok(None);
    }
    let domain = &td.typed.domain;
    if domain.name.as_deref() != Some(DOMAIN_NAME) || domain.version.as_deref() != Some(DOMAIN_VERSION) {
        return Err(reject(
            codes::TYPED_DATA,
            format!("an Order for {:?} {:?}, not the 1inch router v6", domain.name, domain.version),
        ));
    }
    let fields: Option<Vec<(&str, &str)>> = td.raw["types"]["Order"].as_array().map(|a| {
        a.iter()
            .map(|f| (f["name"].as_str().unwrap_or(""), f["type"].as_str().unwrap_or("")))
            .collect()
    });
    if fields.as_deref() != Some(ORDER_FIELDS) {
        return Err(reject(codes::TYPED_DATA, "the Order type isn't the Limit Order Protocol v4 one"));
    }
    let m = td.message();
    Ok(Some(OrderInfo {
        salt: typed_data::field_u256(m, "salt")?,
        maker: typed_data::field_address(m, "maker")?,
        receiver: typed_data::field_address(m, "receiver")?,
        maker_asset: typed_data::field_address(m, "makerAsset")?,
        taker_asset: typed_data::field_address(m, "takerAsset")?,
        making_amount: typed_data::field_u256(m, "makingAmount")?,
        taking_amount: typed_data::field_u256(m, "takingAmount")?,
        traits: MakerTraits(typed_data::field_u256(m, "makerTraits")?),
    }))
}

/// What kind of order it is, for logs and for the expiry bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// No extension: the order is exactly what is signed.
    Limit,
    /// An extension with a post-interaction: Fusion, or a limit order with fees.
    Extension,
    /// Fusion+: the taker asset is the cross-chain placeholder.
    CrossChain,
}

/// The rules every 1inch order must meet, whether signed as typed data or created on-chain.
pub fn check(o: &OrderInfo, account: Address, now: u64, cfg: &Config) -> Result<Kind, Rejection> {
    if o.maker != account {
        return Err(reject(codes::RECIPIENT, format!("the order's maker {} isn't your account", o.maker)));
    }
    if o.making_amount.is_zero() || o.taking_amount.is_zero() {
        return Err(reject(codes::UNEXPECTED_FLOW, "an order with a zero amount"));
    }
    if o.maker_asset == o.taker_asset || o.maker_asset == Address::ZERO || o.taker_asset == Address::ZERO {
        return Err(reject(codes::UNEXPECTED_FLOW, "an order whose assets don't make a trade"));
    }
    let t = o.traits;
    if t.pre_interaction() {
        // The interface's orders never ask for a pre-interaction: it would run code chosen by
        // the extension before the maker's tokens move.
        return Err(reject("oneinch_pre_interaction", "orders with a pre-interaction aren't signed"));
    }
    let kind = if o.taker_asset == TRUE_ERC20 {
        if !t.has_extension() {
            return Err(reject(codes::CROSS_CHAIN, "a cross-chain order without its escrow extension"));
        }
        Kind::CrossChain
    } else if t.has_extension() {
        Kind::Extension
    } else {
        Kind::Limit
    };
    if kind != Kind::Limit && !cfg.sign_extension_orders {
        return Err(reject(
            "oneinch_extension_order",
            "orders whose terms are partly in an unsigned extension are switched off (ONEINCH_SIGN_EXTENSION_ORDERS)",
        ));
    }
    if kind == Kind::Extension && !t.post_interaction() {
        // Fusion orders always settle through the settlement extension's post-interaction.
        return Err(reject("oneinch_extension_order", "an order with an extension but no settlement post-interaction"));
    }
    let expiration = t.expiration();
    if expiration == 0 {
        return Err(reject(codes::DEADLINE, "an order that never expires"));
    }
    let max = if kind == Kind::Limit { MAX_LIMIT_ORDER } else { MAX_EXTENSION_ORDER };
    filters::deadline(now, U256::from(expiration), max, "order expiration")?;
    // Who receives the taker asset (on the destination chain, for Fusion+).
    if o.receiver != Address::ZERO && o.receiver != account {
        if kind == Kind::Extension && EXTENSION_RECEIVERS.contains(&o.receiver) {
            if !cfg.allow_hidden_receiver {
                return Err(reject(
                    codes::RECIPIENT,
                    "the order pays a 1inch fee extension, which forwards to a receiver the signature doesn't show \
                     (ONEINCH_ALLOW_HIDDEN_RECEIVER)",
                ));
            }
        } else {
            return Err(reject(codes::RECIPIENT, format!("the order's receiver {} isn't your account", o.receiver)));
        }
    }
    Ok(kind)
}

/// `NativeOrderFactory.create(order)` must send exactly `makingAmount` of the native token, for
/// an order selling the chain's wrapped native token. The factory itself requires `maker ==
/// msg.sender` and a non-zero receiver.
pub fn check_native(o: &OrderInfo, value: U256, wrapped_native: Address) -> Verdict {
    if o.maker_asset != wrapped_native {
        return Err(reject(codes::UNEXPECTED_FLOW, "a native order must sell the wrapped native token"));
    }
    if value != o.making_amount {
        return Err(reject(codes::VALUE, format!("the call sends {value} wei for an order of {}", o.making_amount)));
    }
    if o.receiver == Address::ZERO {
        return Err(reject(codes::RECIPIENT, "a native order needs an explicit receiver"));
    }
    Ok(())
}
