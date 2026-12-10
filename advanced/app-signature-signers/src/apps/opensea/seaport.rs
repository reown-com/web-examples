//! Seaport 1.6: ABI bindings, and one normalized view ([`OrderView`]) of an order whichever way
//! it arrives: EIP-712 `OrderComponents` (a listing or offer to sign), or an order inside a
//! fulfillment call (`BasicOrderParameters`, `Order`, `AdvancedOrder`).
//!
//! Source: https://github.com/ProjectOpenSea/seaport-types/blob/main/src/lib/ConsiderationStructs.sol
//! and https://github.com/ProjectOpenSea/seaport-types/blob/main/src/interfaces/SeaportInterface.sol

#![allow(missing_docs)]

use {
    crate::{
        filters::typed_data::{field_address, field_array, field_u256},
        policy::{Rejection, codes},
    },
    alloy::{
        primitives::{Address, B256, U256},
        sol,
    },
    serde_json::Value,
};

sol! {
    struct OfferItem {
        uint8 itemType;
        address token;
        uint256 identifierOrCriteria;
        uint256 startAmount;
        uint256 endAmount;
    }

    struct ConsiderationItem {
        uint8 itemType;
        address token;
        uint256 identifierOrCriteria;
        uint256 startAmount;
        uint256 endAmount;
        address recipient;
    }

    struct OrderParameters {
        address offerer;
        address zone;
        OfferItem[] offer;
        ConsiderationItem[] consideration;
        uint8 orderType;
        uint256 startTime;
        uint256 endTime;
        bytes32 zoneHash;
        uint256 salt;
        bytes32 conduitKey;
        uint256 totalOriginalConsiderationItems;
    }

    struct OrderComponents {
        address offerer;
        address zone;
        OfferItem[] offer;
        ConsiderationItem[] consideration;
        uint8 orderType;
        uint256 startTime;
        uint256 endTime;
        bytes32 zoneHash;
        uint256 salt;
        bytes32 conduitKey;
        uint256 counter;
    }

    struct Order {
        OrderParameters parameters;
        bytes signature;
    }

    struct AdvancedOrder {
        OrderParameters parameters;
        uint120 numerator;
        uint120 denominator;
        bytes signature;
        bytes extraData;
    }

    struct CriteriaResolver {
        uint256 orderIndex;
        uint8 side;
        uint256 index;
        uint256 identifier;
        bytes32[] criteriaProof;
    }

    struct FulfillmentComponent {
        uint256 orderIndex;
        uint256 itemIndex;
    }

    struct Fulfillment {
        FulfillmentComponent[] offerComponents;
        FulfillmentComponent[] considerationComponents;
    }

    struct AdditionalRecipient {
        uint256 amount;
        address recipient;
    }

    struct BasicOrderParameters {
        address considerationToken;
        uint256 considerationIdentifier;
        uint256 considerationAmount;
        address offerer;
        address zone;
        address offerToken;
        uint256 offerIdentifier;
        uint256 offerAmount;
        uint8 basicOrderType;
        uint256 startTime;
        uint256 endTime;
        bytes32 zoneHash;
        uint256 salt;
        bytes32 offererConduitKey;
        bytes32 fulfillerConduitKey;
        uint256 totalOriginalAdditionalRecipients;
        AdditionalRecipient[] additionalRecipients;
        bytes signature;
    }

    interface ISeaport {
        function fulfillBasicOrder(BasicOrderParameters parameters) external payable returns (bool fulfilled);
        function fulfillBasicOrder_efficient_6GL6yc(BasicOrderParameters parameters) external payable returns (bool fulfilled);
        function fulfillOrder(Order order, bytes32 fulfillerConduitKey) external payable returns (bool fulfilled);
        function fulfillAdvancedOrder(AdvancedOrder advancedOrder, CriteriaResolver[] criteriaResolvers, bytes32 fulfillerConduitKey, address recipient) external payable returns (bool fulfilled);
        function fulfillAvailableOrders(Order[] orders, FulfillmentComponent[][] offerFulfillments, FulfillmentComponent[][] considerationFulfillments, bytes32 fulfillerConduitKey, uint256 maximumFulfilled) external payable;
        function fulfillAvailableAdvancedOrders(AdvancedOrder[] advancedOrders, CriteriaResolver[] criteriaResolvers, FulfillmentComponent[][] offerFulfillments, FulfillmentComponent[][] considerationFulfillments, bytes32 fulfillerConduitKey, address recipient, uint256 maximumFulfilled) external payable;
        function matchOrders(Order[] orders, Fulfillment[] fulfillments) external payable;
        function matchAdvancedOrders(AdvancedOrder[] orders, CriteriaResolver[] criteriaResolvers, Fulfillment[] fulfillments, address recipient) external payable;
        function cancel(OrderComponents[] orders) external returns (bool cancelled);
        function validate(Order[] orders) external returns (bool validated);
        function incrementCounter() external returns (uint256 newCounter);
    }
}

/// `ItemType`.
pub const NATIVE: u8 = 0;
pub const ERC20: u8 = 1;
pub const ERC721: u8 = 2;
pub const ERC1155: u8 = 3;
pub const ERC721_WITH_CRITERIA: u8 = 4;
pub const ERC1155_WITH_CRITERIA: u8 = 5;

/// `OrderType`: `CONTRACT` orders are generated by a contract offerer at fill time.
pub const CONTRACT_ORDER: u8 = 4;

fn reject(msg: impl Into<String>) -> Rejection {
    Rejection::new(codes::TYPED_DATA, msg)
}

/// One offer or consideration item. `recipient` is `None` for offer items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: u8,
    pub token: Address,
    pub id: U256,
    pub start: U256,
    pub end: U256,
    pub recipient: Option<Address>,
}

impl Item {
    pub fn is_nft(&self) -> bool {
        (ERC721..=ERC1155_WITH_CRITERIA).contains(&self.kind)
    }

    pub fn is_criteria(&self) -> bool {
        self.kind == ERC721_WITH_CRITERIA || self.kind == ERC1155_WITH_CRITERIA
    }

    pub fn is_payment(&self) -> bool {
        self.kind == NATIVE || self.kind == ERC20
    }

    /// The currency of a payment item: the zero address for the native token.
    pub fn currency(&self) -> Address {
        if self.kind == NATIVE { Address::ZERO } else { self.token }
    }

    pub fn min(&self) -> U256 {
        self.start.min(self.end)
    }

    pub fn max(&self) -> U256 {
        self.start.max(self.end)
    }

    /// The asset this item moves, once its identifier is known.
    pub fn asset(&self, id: U256) -> crate::simulate::Asset {
        use crate::simulate::Asset;
        match self.kind {
            NATIVE => Asset::Native,
            ERC20 => Asset::Erc20 { token: self.token },
            ERC721 | ERC721_WITH_CRITERIA => Asset::Erc721 { token: self.token, id },
            _ => Asset::Erc1155 { token: self.token, id },
        }
    }

    /// Scales amounts for a partial fill (`numerator / denominator`), as Seaport does.
    fn scaled(mut self, num: U256, den: U256) -> Self {
        if num != den && !den.is_zero() {
            self.start = self.start * num / den;
            self.end = self.end * num / den;
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderView {
    pub offerer: Address,
    pub zone: Address,
    pub offer: Vec<Item>,
    pub consideration: Vec<Item>,
    pub order_type: u8,
    pub start_time: U256,
    pub end_time: U256,
    pub zone_hash: B256,
    pub salt: U256,
    pub conduit_key: B256,
}

impl OrderView {
    /// The all-zero order seaport-js pads bulk order trees with (`getDefaultValue`): it moves
    /// nothing and no signature can be valid for it (its offerer is the zero address).
    pub fn is_padding(&self) -> bool {
        self.offerer == Address::ZERO
            && self.zone == Address::ZERO
            && self.offer.is_empty()
            && self.consideration.is_empty()
            && self.order_type == 0
            && self.start_time.is_zero()
            && self.end_time.is_zero()
            && self.zone_hash.is_zero()
            && self.salt.is_zero()
            && self.conduit_key.is_zero()
    }

    pub fn from_parameters(p: &OrderParameters, num: U256, den: U256) -> Self {
        Self {
            offerer: p.offerer,
            zone: p.zone,
            offer: p
                .offer
                .iter()
                .map(|o| {
                    Item {
                        kind: o.itemType,
                        token: o.token,
                        id: o.identifierOrCriteria,
                        start: o.startAmount,
                        end: o.endAmount,
                        recipient: None,
                    }
                    .scaled(num, den)
                })
                .collect(),
            consideration: p
                .consideration
                .iter()
                .map(|c| {
                    Item {
                        kind: c.itemType,
                        token: c.token,
                        id: c.identifierOrCriteria,
                        start: c.startAmount,
                        end: c.endAmount,
                        recipient: Some(c.recipient),
                    }
                    .scaled(num, den)
                })
                .collect(),
            order_type: p.orderType,
            start_time: p.startTime,
            end_time: p.endTime,
            zone_hash: p.zoneHash,
            salt: p.salt,
            conduit_key: p.conduitKey,
        }
    }

    pub fn from_components(c: &OrderComponents) -> Self {
        Self::from_parameters(
            &OrderParameters {
                offerer: c.offerer,
                zone: c.zone,
                offer: c.offer.clone(),
                consideration: c.consideration.clone(),
                orderType: c.orderType,
                startTime: c.startTime,
                endTime: c.endTime,
                zoneHash: c.zoneHash,
                salt: c.salt,
                conduitKey: c.conduitKey,
                totalOriginalConsiderationItems: U256::from(c.consideration.len()),
            },
            U256::from(1),
            U256::from(1),
        )
    }

    /// A basic order, expanded the way Seaport expands it
    /// (`BasicOrderFulfiller._prepareBasicFulfillment`): route = `basicOrderType / 4`, order type
    /// = `basicOrderType % 4`. Routes 0-3 sell an NFT for ETH or an ERC-20 (the fulfiller pays the
    /// offerer and the additional recipients); routes 4-5 are offers: the offerer gives an ERC-20
    /// for the fulfiller's NFT and pays the additional recipients out of it.
    pub fn from_basic(p: &BasicOrderParameters) -> Result<Self, Rejection> {
        let route = p.basicOrderType / 4;
        let (offer_kind, consideration_kind, extra_kind, extra_token) = match route {
            0 => (ERC721, NATIVE, NATIVE, Address::ZERO),
            1 => (ERC1155, NATIVE, NATIVE, Address::ZERO),
            2 => (ERC721, ERC20, ERC20, p.considerationToken),
            3 => (ERC1155, ERC20, ERC20, p.considerationToken),
            4 => (ERC20, ERC721, ERC20, p.offerToken),
            5 => (ERC20, ERC1155, ERC20, p.offerToken),
            _ => return Err(reject(format!("basic order type {} doesn't exist", p.basicOrderType))),
        };
        let item = |kind, token, id, amount, recipient| Item {
            kind,
            token,
            id,
            start: amount,
            end: amount,
            recipient,
        };
        let mut consideration = vec![item(
            consideration_kind,
            p.considerationToken,
            p.considerationIdentifier,
            p.considerationAmount,
            Some(p.offerer),
        )];
        consideration.extend(
            p.additionalRecipients
                .iter()
                .map(|r| item(extra_kind, extra_token, U256::ZERO, r.amount, Some(r.recipient))),
        );
        Ok(Self {
            offerer: p.offerer,
            zone: p.zone,
            offer: vec![item(offer_kind, p.offerToken, p.offerIdentifier, p.offerAmount, None)],
            consideration,
            order_type: p.basicOrderType % 4,
            start_time: p.startTime,
            end_time: p.endTime,
            zone_hash: p.zoneHash,
            salt: p.salt,
            conduit_key: p.offererConduitKey,
        })
    }

    /// `OrderComponents` from EIP-712 JSON, read field by field.
    pub fn from_json(v: &Value) -> Result<Self, Rejection> {
        let small = |v: &Value, f: &str| -> Result<u8, Rejection> {
            let n = field_u256(v, f)?;
            u8::try_from(n).map_err(|_| reject(format!("{f} {n} is out of range")))
        };
        let item = |o: &Value, with_recipient: bool| -> Result<Item, Rejection> {
            Ok(Item {
                kind: small(o, "itemType")?,
                token: field_address(o, "token")?,
                id: field_u256(o, "identifierOrCriteria")?,
                start: field_u256(o, "startAmount")?,
                end: field_u256(o, "endAmount")?,
                recipient: if with_recipient { Some(field_address(o, "recipient")?) } else { None },
            })
        };
        let b32 = |f: &str| -> Result<B256, Rejection> {
            v.get(f)
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<B256>().ok())
                .ok_or_else(|| reject(format!("{f} isn't 32 bytes")))
        };
        Ok(Self {
            offerer: field_address(v, "offerer")?,
            zone: field_address(v, "zone")?,
            offer: field_array(v, "offer")?.iter().map(|o| item(o, false)).collect::<Result<_, _>>()?,
            consideration: field_array(v, "consideration")?
                .iter()
                .map(|o| item(o, true))
                .collect::<Result<_, _>>()?,
            order_type: small(v, "orderType")?,
            start_time: field_u256(v, "startTime")?,
            end_time: field_u256(v, "endTime")?,
            zone_hash: b32("zoneHash")?,
            salt: field_u256(v, "salt")?,
            conduit_key: b32("conduitKey")?,
        })
    }
}

/// Seaport's EIP-712 struct definitions (`EIP_712_ORDER_TYPE` in seaport-js). Typed data is only
/// read if it declares exactly these, so the fields read are the fields signed.
pub const ORDER_TYPES: &[(&str, &[(&str, &str)])] = &[
    (
        "OrderComponents",
        &[
            ("offerer", "address"),
            ("zone", "address"),
            ("offer", "OfferItem[]"),
            ("consideration", "ConsiderationItem[]"),
            ("orderType", "uint8"),
            ("startTime", "uint256"),
            ("endTime", "uint256"),
            ("zoneHash", "bytes32"),
            ("salt", "uint256"),
            ("conduitKey", "bytes32"),
            ("counter", "uint256"),
        ],
    ),
    (
        "OfferItem",
        &[
            ("itemType", "uint8"),
            ("token", "address"),
            ("identifierOrCriteria", "uint256"),
            ("startAmount", "uint256"),
            ("endAmount", "uint256"),
        ],
    ),
    (
        "ConsiderationItem",
        &[
            ("itemType", "uint8"),
            ("token", "address"),
            ("identifierOrCriteria", "uint256"),
            ("startAmount", "uint256"),
            ("endAmount", "uint256"),
            ("recipient", "address"),
        ],
    ),
];

/// Seaport accepts bulk order trees of height 1 to 24 (`getBulkOrderTypes`). The policy reads at
/// most 2^12 leaves: OpenSea's bulk listings are far smaller, and every leaf must be checked.
pub const MAX_BULK_HEIGHT: usize = 12;

/// The declared types must be exactly Seaport's; for `BulkOrder`, also
/// `BulkOrder(OrderComponents[2]…[2] tree)`. Returns the tree height (0 for a single order).
pub fn check_types(raw: &Value, primary: &str) -> Result<usize, Rejection> {
    let types = raw
        .get("types")
        .and_then(Value::as_object)
        .ok_or_else(|| reject("typed data without types"))?;
    for (name, fields) in ORDER_TYPES {
        let declared = types
            .get(*name)
            .and_then(Value::as_array)
            .ok_or_else(|| reject(format!("typed data without the {name} type")))?;
        let same = declared.len() == fields.len()
            && declared
                .iter()
                .zip(fields.iter())
                .all(|(d, (n, t))| d["name"] == *n && d["type"] == *t);
        if !same {
            return Err(reject(format!("{name} isn't Seaport's {name}")));
        }
    }
    let allowed_extra = if primary == "BulkOrder" { 1 } else { 0 };
    // EIP712Domain plus Seaport's three, plus BulkOrder.
    let others = types
        .keys()
        .filter(|k| *k != "EIP712Domain" && !ORDER_TYPES.iter().any(|(n, _)| n == k))
        .count();
    if others != allowed_extra {
        return Err(reject("typed data declares types Seaport doesn't use"));
    }
    if primary != "BulkOrder" {
        return Ok(0);
    }
    let bulk = types
        .get("BulkOrder")
        .and_then(Value::as_array)
        .ok_or_else(|| reject("BulkOrder without its type"))?;
    let [field] = bulk.as_slice() else {
        return Err(reject("BulkOrder must have exactly one field, tree"));
    };
    let ty = field["type"].as_str().unwrap_or_default();
    if field["name"] != "tree" || !ty.starts_with("OrderComponents") {
        return Err(reject("BulkOrder's field must be tree: OrderComponents[2]…"));
    }
    let suffix = &ty["OrderComponents".len()..];
    let height = suffix.len() / 3;
    if suffix != "[2]".repeat(height) || height == 0 || height > MAX_BULK_HEIGHT {
        return Err(reject(format!("BulkOrder tree type {ty} isn't a Seaport tree of height 1-{MAX_BULK_HEIGHT}")));
    }
    Ok(height)
}

/// Every leaf of a bulk order tree, in order. The tree must be complete: `2^height` leaves.
pub fn bulk_leaves(tree: &Value, height: usize) -> Result<Vec<OrderView>, Rejection> {
    let mut out = Vec::new();
    fn walk(v: &Value, depth: usize, out: &mut Vec<OrderView>) -> Result<(), Rejection> {
        if depth == 0 {
            out.push(OrderView::from_json(v)?);
            return Ok(());
        }
        match v.as_array() {
            Some(a) if a.len() == 2 => a.iter().try_for_each(|c| walk(c, depth - 1, out)),
            _ => Err(reject("a bulk order tree node isn't a pair")),
        }
    }
    walk(tree, height, &mut out)?;
    Ok(out)
}
