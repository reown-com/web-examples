//! Across deposits: what a SpokePool deposit commits to, however it is reached.
//!
//! Every user-facing flow ends in one `FundsDeposited` on this chain's SpokePool
//! (https://github.com/across-protocol/contracts/blob/master/contracts/spoke-pools/SpokePool.sol):
//! `deposit` / `depositV3` / `depositNow` / `depositV3Now` called directly, the
//! `SpokePoolVerifier` for native deposits, or the `SpokePoolPeriphery` (swap-and-bridge, gasless
//! deposits). Each is normalized into a [`Deposit`] and checked by [`Deposit::check`]:
//!
//! - the depositor is the user (the depositor is refunded if the deposit expires, and may speed
//!   it up);
//! - the destination chain is one Across serves, and not this chain;
//! - the output token is the destination chain's equivalent of the input token, and the output
//!   amount is within the fee cap of the input (relay and LP fees are taken from the spread);
//! - the quote is recent and the fill deadline within the SpokePool's buffer (6 hours), so funds
//!   aren't locked for long if nobody fills;
//! - exclusivity ends before the fill deadline;
//! - the recipient is the user, or Across's `MulticallHandler` with a message that only drains
//!   the output to the user (the shape the Across interface and Swap API send).
//!
//! Source-chain simulation can't see the destination leg. These static checks are what stands
//! for it; see `guarantees/across.md`.

#![allow(missing_docs)]

use {
    super::addresses::{self, Class},
    crate::{
        filters::cross_chain::{self, evm_address},
        policy::{CrossChainLeg, Rejection, Verdict, codes},
    },
    alloy::{
        primitives::{Address, B256, Bytes, U256},
        sol,
        sol_types::{SolCall, SolValue},
    },
};

sol! {
    interface ISpokePool {
        function deposit(bytes32 depositor, bytes32 recipient, bytes32 inputToken, bytes32 outputToken, uint256 inputAmount, uint256 outputAmount, uint256 destinationChainId, bytes32 exclusiveRelayer, uint32 quoteTimestamp, uint32 fillDeadline, uint32 exclusivityParameter, bytes message) external payable;
        function depositV3(address depositor, address recipient, address inputToken, address outputToken, uint256 inputAmount, uint256 outputAmount, uint256 destinationChainId, address exclusiveRelayer, uint32 quoteTimestamp, uint32 fillDeadline, uint32 exclusivityParameter, bytes message) external payable;
        function depositNow(bytes32 depositor, bytes32 recipient, bytes32 inputToken, bytes32 outputToken, uint256 inputAmount, uint256 outputAmount, uint256 destinationChainId, bytes32 exclusiveRelayer, uint32 fillDeadlineOffset, uint32 exclusivityParameter, bytes message) external payable;
        function depositV3Now(address depositor, address recipient, address inputToken, address outputToken, uint256 inputAmount, uint256 outputAmount, uint256 destinationChainId, address exclusiveRelayer, uint32 fillDeadlineOffset, uint32 exclusivityParameter, bytes message) external payable;
        function speedUpDeposit(bytes32 depositor, uint256 depositId, uint256 updatedOutputAmount, bytes32 updatedRecipient, bytes updatedMessage, bytes depositorSignature) external;
        function speedUpV3Deposit(address depositor, uint256 depositId, uint256 updatedOutputAmount, address updatedRecipient, bytes updatedMessage, bytes depositorSignature) external;
    }

    interface ISpokePoolVerifier {
        function deposit(address spokePool, bytes32 recipient, bytes32 inputToken, uint256 inputAmount, bytes32 outputToken, uint256 outputAmount, uint256 destinationChainId, bytes32 exclusiveRelayer, uint32 quoteTimestamp, uint32 fillDeadline, uint32 exclusivityDeadline, bytes message) external payable;
    }

    /// https://github.com/across-protocol/contracts/blob/master/contracts/handlers/MulticallHandler.sol
    struct HandlerCall {
        address target;
        bytes callData;
        uint256 value;
    }

    struct Instructions {
        HandlerCall[] calls;
        address fallbackRecipient;
    }

    interface IMulticallHandler {
        function drainLeftoverTokens(address token, address destination) external;
    }

    /// https://github.com/across-protocol/contracts/blob/master/contracts/periphery/AcrossEventEmitter.sol
    interface IAcrossEventEmitter {
        function emitData(bytes data) external;
    }
}

/// `depositQuoteTimeBuffer` and `fillDeadlineBuffer` on every SpokePool listed (read on-chain:
/// 3600 and 21600). The SpokePool enforces both; the policy refuses early with a clear reason.
pub const QUOTE_BUFFER: u64 = 3600;
pub const FILL_DEADLINE_BUFFER: u64 = 21_600;
/// Clock skew allowed between the signer and the chain.
pub const SKEW: u64 = 300;
/// `MAX_EXCLUSIVITY_PERIOD_SECONDS` and the periphery's `MAX_RELATIVE_TIME_SECONDS`: values at
/// most this are offsets from the block time, larger ones timestamps.
pub const MAX_RELATIVE: u64 = 31_536_000;

pub fn bad(msg: impl Into<String>) -> Rejection {
    Rejection::new(codes::MALFORMED, msg)
}

pub fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

/// A time as the calling contract interprets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// A timestamp.
    At(u64),
    /// The block time minus this many seconds (periphery quote timestamps).
    Ago(u64),
    /// The block time plus this many seconds (`depositNow`, periphery fill deadlines).
    In(u64),
    /// The block time (`depositNow`'s quote timestamp).
    Now,
}

impl When {
    pub fn resolve(self, now: u64) -> u64 {
        match self {
            Self::At(t) => t,
            Self::Ago(d) => now.saturating_sub(d),
            Self::In(d) => now + d,
            Self::Now => now,
        }
    }

    /// How the periphery reads a quote timestamp: an offset into the past if small.
    pub fn periphery_quote(t: u32) -> Self {
        if u64::from(t) <= MAX_RELATIVE { Self::Ago(t.into()) } else { Self::At(t.into()) }
    }

    /// How the periphery reads a fill deadline: an offset into the future if small.
    pub fn periphery_fill(t: u32) -> Self {
        if u64::from(t) <= MAX_RELATIVE { Self::In(t.into()) } else { Self::At(t.into()) }
    }
}

/// One deposit, normalized across the functions that make it.
#[derive(Debug, Clone)]
pub struct Deposit {
    pub depositor: B256,
    pub recipient: B256,
    pub input_token: B256,
    pub output_token: B256,
    pub input_amount: U256,
    pub output_amount: U256,
    pub destination_chain: U256,
    pub exclusive_relayer: B256,
    pub quote: When,
    pub fill: When,
    pub exclusivity: u32,
    pub message: Bytes,
}

/// What a checked deposit commits to.
#[derive(Debug, Clone)]
pub struct Checked {
    pub input_token: Address,
    pub leg: CrossChainLeg,
    pub summary: String,
}

/// What the checks need from the request and the configuration.
#[derive(Debug, Clone, Copy)]
pub struct Context {
    pub account: Address,
    pub chain_id: u64,
    pub now: u64,
    /// The largest share of the input the relay may keep (relay, LP and gas fees together).
    pub max_fee_bps: u32,
}

fn word(a: Address) -> B256 {
    a.into_word()
}

fn evm(w: B256, what: &str) -> Result<Address, Rejection> {
    evm_address(w).ok_or_else(|| bad(format!("{what} isn't an EVM address")))
}

/// `amount` of a token with `decimals`, scaled to 18 decimals.
fn scale(amount: U256, decimals: u8) -> U256 {
    match decimals.cmp(&18) {
        std::cmp::Ordering::Less => amount.saturating_mul(U256::from(10).pow(U256::from(18 - decimals))),
        std::cmp::Ordering::Equal => amount,
        std::cmp::Ordering::Greater => amount / U256::from(10).pow(U256::from(decimals - 18)),
    }
}

/// `output` (of `out_decimals`) is at least `input` (of `in_decimals`) minus `bps`.
pub fn within_fee(input: U256, in_decimals: u8, output: U256, out_decimals: u8, bps: u32) -> bool {
    let (i, o) = (scale(input, in_decimals), scale(output, out_decimals));
    o.saturating_mul(U256::from(10_000)) >= i.saturating_mul(U256::from(10_000 - bps.min(10_000)))
}

impl Deposit {
    /// Checks the deposit as made on `cx.chain_id`. `extra_input` is anything the user pays on
    /// top of `input_amount` in the input token (gasless submission fees), counted as fees.
    pub fn check(&self, cx: &Context, extra_input: U256) -> Result<Checked, Rejection> {
        let depositor = evm(self.depositor, "depositor")?;
        if depositor != cx.account {
            return Err(reject(codes::RECIPIENT, format!("the depositor {depositor} isn't your account: it gets the refund if nobody fills")));
        }
        let dest: u64 = self.destination_chain.try_into().map_err(|_| bad("destination chain out of range"))?;
        if dest == cx.chain_id || !addresses::is_destination(dest) {
            return Err(reject(codes::CROSS_CHAIN, format!("Across doesn't bridge from chain {} to chain {dest}", cx.chain_id)));
        }
        let input_token = evm(self.input_token, "input token")?;
        let (in_class, in_dec) = addresses::token(cx.chain_id, input_token)
            .ok_or_else(|| reject("across_unknown_token", format!("{input_token} isn't a token Across bridges on chain {}", cx.chain_id)))?;
        let output_token = evm(self.output_token, "output token")?;
        let (out_class, out_dec) = addresses::token(dest, output_token)
            .ok_or_else(|| reject("across_unknown_token", format!("{output_token} isn't a token Across delivers on chain {dest}")))?;
        if in_class != out_class {
            return Err(reject("across_output_token", format!("bridging {in_class:?} must deliver {in_class:?}, not {out_class:?}")));
        }
        if self.input_amount.is_zero() || self.output_amount.is_zero() {
            return Err(reject(codes::UNEXPECTED_FLOW, "a deposit of nothing, or for nothing"));
        }
        let paid = self.input_amount.saturating_add(extra_input);
        if !within_fee(paid, in_dec, self.output_amount, out_dec, cx.max_fee_bps) {
            return Err(reject(
                "across_fee_too_high",
                format!("{} out for {paid} in costs more than {} bps", self.output_amount, cx.max_fee_bps),
            ));
        }
        self.check_times(cx.now)?;
        let recipient = self.check_recipient(cx.account, dest, output_token)?;
        let leg = CrossChainLeg {
            destination_chain: dest,
            recipient,
            output_token: Some(word(output_token)),
            min_output: Some(self.output_amount),
        };
        Ok(Checked {
            input_token,
            leg,
            summary: format!(
                "Across deposit of {} {input_token} for {} {output_token} on chain {dest}",
                self.input_amount, self.output_amount
            ),
        })
    }

    fn check_times(&self, now: u64) -> Verdict {
        let quote = self.quote.resolve(now);
        if quote + QUOTE_BUFFER < now || quote > now + SKEW {
            return Err(reject(codes::DEADLINE, format!("quote timestamp {quote} isn't within the last hour")));
        }
        let fill = self.fill.resolve(now);
        if fill <= now || fill > now + FILL_DEADLINE_BUFFER + SKEW {
            return Err(reject(codes::DEADLINE, format!("fill deadline {fill} isn't within the next {FILL_DEADLINE_BUFFER}s")));
        }
        let ex = u64::from(self.exclusivity);
        if ex == 0 {
            return Ok(());
        }
        if self.exclusive_relayer.is_zero() {
            return Err(bad("an exclusivity period without an exclusive relayer"));
        }
        let until = if ex <= MAX_RELATIVE { now + ex } else { ex };
        if until > fill {
            return Err(reject(codes::DEADLINE, "the exclusive relayer would hold the deposit until it expires"));
        }
        Ok(())
    }

    /// The recipient is the user, or the destination's `MulticallHandler` with a message that
    /// only drains the output to the user. Returns the recipient as committed.
    fn check_recipient(&self, account: Address, dest: u64, output_token: Address) -> Result<B256, Rejection> {
        if self.message.is_empty() {
            let leg = CrossChainLeg { destination_chain: dest, recipient: self.recipient, output_token: None, min_output: None };
            cross_chain::check_leg(account, &leg, &[dest])?;
            return Ok(self.recipient);
        }
        let handler = addresses::multicall_handler(dest);
        if evm_address(self.recipient).is_none() || evm_address(self.recipient) != handler {
            return Err(reject(
                "across_message_not_allowed",
                "a deposit with a message must pay Across's MulticallHandler on the destination chain",
            ));
        }
        check_message(&self.message, account, handler.expect("checked"), output_token)?;
        Ok(self.recipient)
    }
}

/// A `MulticallHandler` message the policy can read to the end: every call either drains a
/// token from the handler to the user, or emits tracking data (`AcrossEventEmitter.emitData`),
/// and the output token is drained to the user. A swap or any other call on the destination is
/// refused: it can't be simulated from here.
pub fn check_message(message: &[u8], account: Address, handler: Address, output_token: Address) -> Verdict {
    let ins = <Instructions as SolValue>::abi_decode(message).map_err(|e| bad(format!("MulticallHandler message: {e}")))?;
    if ins.fallbackRecipient != Address::ZERO && ins.fallbackRecipient != account {
        return Err(reject(codes::RECIPIENT, format!("the message's fallback recipient {} isn't your account", ins.fallbackRecipient)));
    }
    let mut drains_output = false;
    for (i, c) in ins.calls.iter().enumerate() {
        if !c.value.is_zero() {
            return Err(reject("across_message_not_allowed", format!("message call {i} sends native value")));
        }
        let sel = c.callData.get(..4);
        if c.target == handler {
            if sel != Some(&IMulticallHandler::drainLeftoverTokensCall::SELECTOR[..]) {
                return Err(reject("across_message_not_allowed", format!("message call {i} isn't drainLeftoverTokens")));
            }
            let d = IMulticallHandler::drainLeftoverTokensCall::abi_decode(&c.callData).map_err(|e| bad(format!("drainLeftoverTokens: {e}")))?;
            if d.destination != account {
                return Err(reject(codes::RECIPIENT, format!("message call {i} drains to {}, not your account", d.destination)));
            }
            drains_output |= d.token == output_token;
        } else if sel == Some(&IAcrossEventEmitter::emitDataCall::SELECTOR[..]) && c.target != output_token {
            // Tracking data: a call with no value to a contract that isn't the token can't move
            // the handler's tokens (it holds no approvals).
        } else {
            return Err(reject(
                "across_message_not_allowed",
                format!("message call {i} to {} runs code on the destination chain the policy can't check", c.target),
            ));
        }
    }
    if !drains_output {
        return Err(reject("across_message_not_allowed", "the message never sends the output token to you"));
    }
    Ok(())
}

pub fn decode<C: SolCall>(data: &[u8]) -> Result<C, Rejection> {
    let c = C::abi_decode(data).map_err(|e| bad(format!("{}: {e}", C::SIGNATURE)))?;
    // The Across interface appends an integrator tag after the arguments (`0x1dc0de` and an id;
    // the Swap API uses `0x73c0de`). Anything else trailing is refused.
    let encoded = c.abi_encode();
    let tail = data.get(encoded.len()..).unwrap_or_default();
    if data.get(..encoded.len()) != Some(&encoded[..]) {
        return Err(bad(format!("{}: non-canonical encoding", C::SIGNATURE)));
    }
    if !tail.is_empty() && !(tail.len() <= 32 && (tail.starts_with(&[0x1d, 0xc0, 0xde]) || tail.starts_with(&[0x73, 0xc0, 0xde]))) {
        return Err(bad(format!("{}: unexpected trailing data", C::SIGNATURE)));
    }
    Ok(c)
}

/// The SpokePool's deposit functions, normalized.
pub fn from_spoke_pool(data: &[u8]) -> Result<Option<Deposit>, Rejection> {
    let Some(sel) = data.get(..4) else { return Ok(None) };
    let d = if sel == ISpokePool::depositCall::SELECTOR {
        let c: ISpokePool::depositCall = decode(data)?;
        Deposit {
            depositor: c.depositor,
            recipient: c.recipient,
            input_token: c.inputToken,
            output_token: c.outputToken,
            input_amount: c.inputAmount,
            output_amount: c.outputAmount,
            destination_chain: c.destinationChainId,
            exclusive_relayer: c.exclusiveRelayer,
            quote: When::At(c.quoteTimestamp.into()),
            fill: When::At(c.fillDeadline.into()),
            exclusivity: c.exclusivityParameter,
            message: c.message,
        }
    } else if sel == ISpokePool::depositV3Call::SELECTOR {
        let c: ISpokePool::depositV3Call = decode(data)?;
        Deposit {
            depositor: word(c.depositor),
            recipient: word(c.recipient),
            input_token: word(c.inputToken),
            output_token: word(c.outputToken),
            input_amount: c.inputAmount,
            output_amount: c.outputAmount,
            destination_chain: c.destinationChainId,
            exclusive_relayer: word(c.exclusiveRelayer),
            quote: When::At(c.quoteTimestamp.into()),
            fill: When::At(c.fillDeadline.into()),
            exclusivity: c.exclusivityParameter,
            message: c.message,
        }
    } else if sel == ISpokePool::depositNowCall::SELECTOR {
        let c: ISpokePool::depositNowCall = decode(data)?;
        Deposit {
            depositor: c.depositor,
            recipient: c.recipient,
            input_token: c.inputToken,
            output_token: c.outputToken,
            input_amount: c.inputAmount,
            output_amount: c.outputAmount,
            destination_chain: c.destinationChainId,
            exclusive_relayer: c.exclusiveRelayer,
            quote: When::Now,
            fill: When::In(c.fillDeadlineOffset.into()),
            exclusivity: c.exclusivityParameter,
            message: c.message,
        }
    } else if sel == ISpokePool::depositV3NowCall::SELECTOR {
        let c: ISpokePool::depositV3NowCall = decode(data)?;
        Deposit {
            depositor: word(c.depositor),
            recipient: word(c.recipient),
            input_token: word(c.inputToken),
            output_token: word(c.outputToken),
            input_amount: c.inputAmount,
            output_amount: c.outputAmount,
            destination_chain: c.destinationChainId,
            exclusive_relayer: word(c.exclusiveRelayer),
            quote: When::Now,
            fill: When::In(c.fillDeadlineOffset.into()),
            exclusivity: c.exclusivityParameter,
            message: c.message,
        }
    } else {
        return Ok(None);
    };
    Ok(Some(d))
}

/// `SpokePoolVerifier.deposit`: a native deposit with `msg.sender` as the depositor.
pub fn from_verifier(data: &[u8], account: Address, spoke_pool: Address) -> Result<Deposit, Rejection> {
    let c: ISpokePoolVerifier::depositCall = decode(data)?;
    if c.spokePool != spoke_pool {
        return Err(reject(codes::CONTRACT, format!("the verifier would deposit into {}, not Across's SpokePool", c.spokePool)));
    }
    Ok(Deposit {
        depositor: word(account),
        recipient: c.recipient,
        input_token: c.inputToken,
        output_token: c.outputToken,
        input_amount: c.inputAmount,
        output_amount: c.outputAmount,
        destination_chain: c.destinationChainId,
        exclusive_relayer: c.exclusiveRelayer,
        quote: When::At(c.quoteTimestamp.into()),
        fill: When::At(c.fillDeadline.into()),
        exclusivity: c.exclusivityDeadline,
        message: c.message,
    })
}

/// A speed-up (`UpdateDepositDetails`, as a transaction or a signature) re-signs a pending
/// deposit's output amount, recipient and message. The deposit itself isn't in the request, so
/// the policy can't compare the new output with the old one; it checks what it can see.
pub fn check_speed_up(account: Address, output: U256, recipient: B256, message: &[u8]) -> Verdict {
    if evm_address(recipient) != Some(account) {
        return Err(reject(codes::RECIPIENT, "a speed-up must keep you as the recipient"));
    }
    if !message.is_empty() {
        return Err(reject("across_message_not_allowed", "a speed-up must not add a message"));
    }
    if output.is_zero() {
        return Err(reject(codes::UNEXPECTED_FLOW, "a speed-up to an output of zero"));
    }
    Ok(())
}

/// The class of `token` on `chain_id`, if Across bridges it.
pub fn class_of(chain_id: u64, token: Address) -> Option<(Class, u8)> {
    addresses::token(chain_id, token)
}
