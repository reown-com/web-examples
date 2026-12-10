//! `SpokePoolPeriphery`: native deposits, swap-and-bridge, and the gasless deposits the user
//! signs and a relayer submits
//! (https://github.com/across-protocol/contracts/blob/master/contracts/periphery/SpokePoolPeriphery.sol,
//! types in `contracts/libraries/PeripherySigningLib.sol`).
//!
//! Swap-and-bridge: the periphery pulls `swapTokenAmount` of `swapToken` from the user, hands it
//! to its `SwapProxy`, which calls `exchange` with `routerCalldata`, and deposits whatever comes
//! back. The periphery reverts unless at least `minExpectedInputTokenAmount` came back, and the
//! proxy sends its whole output balance back, so the exchange call can't redirect the output
//! without the transaction reverting. The policy checks the exchange is allowlisted, the
//! deposit as any other, and (after simulation) that the SpokePool received at least the
//! minimum.

#![allow(missing_docs)]

use {
    super::deposit::{Deposit, When, bad, decode, reject},
    crate::{
        filters::typed_data::{field, field_address, field_u256},
        policy::{Rejection, codes},
        request::parse_u256,
    },
    alloy::{
        primitives::{Address, B256, Bytes, U256},
        sol,
    },
    serde_json::Value,
    std::str::FromStr,
};

sol! {
    #[derive(Debug)]
    struct Fees {
        uint256 amount;
        address recipient;
    }

    #[derive(Debug)]
    struct BaseDepositData {
        address inputToken;
        bytes32 outputToken;
        uint256 outputAmount;
        address depositor;
        bytes32 recipient;
        uint256 destinationChainId;
        bytes32 exclusiveRelayer;
        uint32 quoteTimestamp;
        uint32 fillDeadline;
        uint32 exclusivityParameter;
        bytes message;
    }

    #[derive(Debug)]
    struct SwapAndDepositData {
        Fees submissionFees;
        BaseDepositData depositData;
        address swapToken;
        address exchange;
        uint8 transferType;
        uint256 swapTokenAmount;
        uint256 minExpectedInputTokenAmount;
        bytes routerCalldata;
        bool enableProportionalAdjustment;
        address spokePool;
        uint256 nonce;
    }

    interface ISpokePoolPeriphery {
        function depositNative(address spokePool, address depositor, bytes32 recipient, address inputToken, uint256 inputAmount, bytes32 outputToken, uint256 outputAmount, uint256 destinationChainId, bytes32 exclusiveRelayer, uint32 quoteTimestamp, uint32 fillDeadline, uint32 exclusivityParameter, bytes message) external payable;
        function swapAndBridge(SwapAndDepositData swapAndDepositData) external payable;
    }
}

/// `TransferType`: `Approval`, `Transfer`, `Permit2Approval`.
pub const MAX_TRANSFER_TYPE: u8 = 2;

impl BaseDepositData {
    /// The deposit the periphery makes from it, with periphery time semantics.
    pub fn deposit(&self, input_amount: U256) -> Deposit {
        Deposit {
            depositor: self.depositor.into_word(),
            recipient: self.recipient,
            input_token: self.inputToken.into_word(),
            output_token: self.outputToken,
            input_amount,
            output_amount: self.outputAmount,
            destination_chain: self.destinationChainId,
            exclusive_relayer: self.exclusiveRelayer,
            quote: When::periphery_quote(self.quoteTimestamp),
            fill: When::periphery_fill(self.fillDeadline),
            exclusivity: self.exclusivityParameter,
            message: self.message.clone(),
        }
    }
}

/// A swap the periphery runs before depositing.
#[derive(Debug, Clone)]
pub struct Swap {
    pub swap_token: Address,
    pub swap_amount: U256,
    pub exchange: Address,
    pub transfer_type: u8,
    pub min_expected: U256,
    pub fee: U256,
    pub fee_recipient: Address,
    pub spoke_pool: Address,
    pub nonce: U256,
    pub deposit: BaseDepositData,
}

impl Swap {
    pub fn from_abi(d: SwapAndDepositData) -> Self {
        Self {
            swap_token: d.swapToken,
            swap_amount: d.swapTokenAmount,
            exchange: d.exchange,
            transfer_type: d.transferType,
            min_expected: d.minExpectedInputTokenAmount,
            fee: d.submissionFees.amount,
            fee_recipient: d.submissionFees.recipient,
            spoke_pool: d.spokePool,
            nonce: d.nonce,
            deposit: d.depositData,
        }
    }

    /// Structural checks shared by the transaction and the signed form.
    pub fn check(&self, spoke_pool: Address, exchanges: &[Address]) -> Result<(), Rejection> {
        if self.spoke_pool != spoke_pool {
            return Err(reject(codes::CONTRACT, format!("swap-and-bridge into {}, not Across's SpokePool", self.spoke_pool)));
        }
        if !exchanges.contains(&self.exchange) {
            return Err(reject("across_exchange_not_allowed", format!("swap-and-bridge through {}, which isn't an allowed exchange", self.exchange)));
        }
        if self.transfer_type > MAX_TRANSFER_TYPE {
            return Err(bad("unknown transfer type"));
        }
        if self.swap_amount.is_zero() || self.min_expected.is_zero() {
            return Err(reject(codes::UNEXPECTED_FLOW, "a swap of nothing, or with no minimum"));
        }
        if self.swap_token == self.deposit.inputToken {
            return Err(bad("a swap from the input token to itself"));
        }
        Ok(())
    }
}

pub fn decode_swap_and_bridge(data: &[u8]) -> Result<Swap, Rejection> {
    let c: ISpokePoolPeriphery::swapAndBridgeCall = decode(data)?;
    Ok(Swap::from_abi(c.swapAndDepositData))
}

pub fn decode_deposit_native(data: &[u8], spoke_pool: Address) -> Result<Deposit, Rejection> {
    let c: ISpokePoolPeriphery::depositNativeCall = decode(data)?;
    if c.spokePool != spoke_pool {
        return Err(reject(codes::CONTRACT, format!("a native deposit into {}, not Across's SpokePool", c.spokePool)));
    }
    Ok(Deposit {
        depositor: c.depositor.into_word(),
        recipient: c.recipient,
        input_token: c.inputToken.into_word(),
        output_token: c.outputToken,
        input_amount: c.inputAmount,
        output_amount: c.outputAmount,
        destination_chain: c.destinationChainId,
        exclusive_relayer: c.exclusiveRelayer,
        quote: When::periphery_quote(c.quoteTimestamp),
        fill: When::periphery_fill(c.fillDeadline),
        exclusivity: c.exclusivityParameter,
        message: c.message,
    })
}

// --- Typed data (gasless deposits) -------------------------------------------------------------

/// The EIP-712 field names of each periphery type, as `PeripherySigningLib` defines them. A
/// request whose `types` differ would hash to something the periphery never accepts; it's
/// refused rather than signed.
pub const TYPES: &[(&str, &[&str])] = &[
    ("Fees", &["amount", "recipient"]),
    (
        "BaseDepositData",
        &[
            "inputToken",
            "outputToken",
            "outputAmount",
            "depositor",
            "recipient",
            "destinationChainId",
            "exclusiveRelayer",
            "quoteTimestamp",
            "fillDeadline",
            "exclusivityParameter",
            "message",
        ],
    ),
    ("DepositData", &["submissionFees", "baseDepositData", "inputAmount", "spokePool", "nonce"]),
    (
        "SwapAndDepositData",
        &[
            "submissionFees",
            "depositData",
            "swapToken",
            "exchange",
            "transferType",
            "swapTokenAmount",
            "minExpectedInputTokenAmount",
            "routerCalldata",
            "enableProportionalAdjustment",
            "spokePool",
            "nonce",
        ],
    ),
    ("SignedDepositData", &["depositData", "deadline"]),
    ("SignedSwapAndDepositData", &["swapAndDepositData", "deadline"]),
];

/// Every periphery type the request declares has exactly the expected fields.
pub fn check_types(raw: &Value) -> Result<(), Rejection> {
    let types = raw.get("types").and_then(Value::as_object).ok_or_else(|| bad("typed data without types"))?;
    for (name, fields) in TYPES {
        let Some(decl) = types.get(*name) else { continue };
        let names: Vec<&str> = decl
            .as_array()
            .ok_or_else(|| bad(format!("type {name} isn't a list")))?
            .iter()
            .filter_map(|f| f.get("name").and_then(Value::as_str))
            .collect();
        if names != *fields {
            return Err(reject(codes::TYPED_DATA, format!("type {name} doesn't match Across's")));
        }
    }
    Ok(())
}

fn b256(v: &Value, path: &str) -> Result<B256, Rejection> {
    let s = field(v, path).and_then(Value::as_str).ok_or_else(|| bad(format!("typed data without {path}")))?;
    B256::from_str(s).map_err(|_| bad(format!("{path} isn't 32 bytes")))
}

fn bytes(v: &Value, path: &str) -> Result<Bytes, Rejection> {
    let s = field(v, path).and_then(Value::as_str).ok_or_else(|| bad(format!("typed data without {path}")))?;
    Bytes::from_str(s).map_err(|_| bad(format!("{path} isn't hex bytes")))
}

fn u32_field(v: &Value, path: &str) -> Result<u32, Rejection> {
    field_u256(v, path)?.try_into().map_err(|_| bad(format!("{path} out of range")))
}

fn bool_field(v: &Value, path: &str) -> Result<bool, Rejection> {
    match field(v, path) {
        Some(Value::Bool(b)) => Ok(*b),
        Some(other) => match parse_u256(other) {
            Ok(n) if n.is_zero() => Ok(false),
            Ok(n) if n == U256::from(1) => Ok(true),
            _ => Err(bad(format!("{path} isn't a bool"))),
        },
        None => Err(bad(format!("typed data without {path}"))),
    }
}

fn u8_field(v: &Value, path: &str) -> Result<u8, Rejection> {
    field_u256(v, path)?.try_into().map_err(|_| bad(format!("{path} out of range")))
}

pub fn base_deposit_from_json(v: &Value) -> Result<BaseDepositData, Rejection> {
    Ok(BaseDepositData {
        inputToken: field_address(v, "inputToken")?,
        outputToken: b256(v, "outputToken")?,
        outputAmount: field_u256(v, "outputAmount")?,
        depositor: field_address(v, "depositor")?,
        recipient: b256(v, "recipient")?,
        destinationChainId: field_u256(v, "destinationChainId")?,
        exclusiveRelayer: b256(v, "exclusiveRelayer")?,
        quoteTimestamp: u32_field(v, "quoteTimestamp")?,
        fillDeadline: u32_field(v, "fillDeadline")?,
        exclusivityParameter: u32_field(v, "exclusivityParameter")?,
        message: bytes(v, "message")?,
    })
}

/// `DepositData` (a gasless deposit without a swap).
#[derive(Debug, Clone)]
pub struct SignedDeposit {
    pub fee: U256,
    pub fee_recipient: Address,
    pub base: BaseDepositData,
    pub input_amount: U256,
    pub spoke_pool: Address,
    pub nonce: U256,
}

pub fn deposit_data_from_json(v: &Value) -> Result<SignedDeposit, Rejection> {
    let base = field(v, "baseDepositData").ok_or_else(|| bad("typed data without baseDepositData"))?;
    Ok(SignedDeposit {
        fee: field_u256(v, "submissionFees.amount")?,
        fee_recipient: field_address(v, "submissionFees.recipient")?,
        base: base_deposit_from_json(base)?,
        input_amount: field_u256(v, "inputAmount")?,
        spoke_pool: field_address(v, "spokePool")?,
        nonce: field_u256(v, "nonce")?,
    })
}

pub fn swap_data_from_json(v: &Value) -> Result<Swap, Rejection> {
    let base = field(v, "depositData").ok_or_else(|| bad("typed data without depositData"))?;
    Ok(Swap::from_abi(SwapAndDepositData {
        submissionFees: Fees { amount: field_u256(v, "submissionFees.amount")?, recipient: field_address(v, "submissionFees.recipient")? },
        depositData: base_deposit_from_json(base)?,
        swapToken: field_address(v, "swapToken")?,
        exchange: field_address(v, "exchange")?,
        transferType: u8_field(v, "transferType")?,
        swapTokenAmount: field_u256(v, "swapTokenAmount")?,
        minExpectedInputTokenAmount: field_u256(v, "minExpectedInputTokenAmount")?,
        routerCalldata: bytes(v, "routerCalldata")?,
        enableProportionalAdjustment: bool_field(v, "enableProportionalAdjustment")?,
        spokePool: field_address(v, "spokePool")?,
        nonce: field_u256(v, "nonce")?,
    }))
}
