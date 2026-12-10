//! Liquidity positions: the v3 NonfungiblePositionManager and the v4 PositionManager.
//!
//! v3 (https://github.com/Uniswap/v3-periphery/blob/main/contracts/NonfungiblePositionManager.sol):
//! the interface sends `multicall([...])` of `createAndInitializePoolIfNecessary`, `mint`,
//! `increaseLiquidity`, `decreaseLiquidity`, `collect`, `burn`, `refundETH`, `unwrapWETH9`,
//! `sweepToken`. v4 (https://github.com/Uniswap/v4-periphery/blob/main/src/PositionManager.sol):
//! `multicall([initializePool?, permitBatch?, modifyLiquidities(plan, deadline)])`.

#![allow(missing_docs)]

use {
    super::{
        MAX_TX_DEADLINE, Plan,
        pools::v3_pool,
        v4::{self, Executor},
    },
    crate::{
        filters,
        policy::{Rejection, Verdict, codes},
        request::Call,
        simulate::Asset,
    },
    alloy::{
        primitives::{Address, Bytes, U256},
        sol,
        sol_types::SolCall,
    },
    std::collections::BTreeSet,
};

sol! {
    interface INonfungiblePositionManager {
        struct MintParams { address token0; address token1; uint24 fee; int24 tickLower; int24 tickUpper; uint256 amount0Desired; uint256 amount1Desired; uint256 amount0Min; uint256 amount1Min; address recipient; uint256 deadline; }
        struct IncreaseLiquidityParams { uint256 tokenId; uint256 amount0Desired; uint256 amount1Desired; uint256 amount0Min; uint256 amount1Min; uint256 deadline; }
        struct DecreaseLiquidityParams { uint256 tokenId; uint128 liquidity; uint256 amount0Min; uint256 amount1Min; uint256 deadline; }
        struct CollectParams { uint256 tokenId; address recipient; uint128 amount0Max; uint128 amount1Max; }

        function multicall(bytes[] data) external payable returns (bytes[] results);
        function mint(MintParams params) external payable;
        function increaseLiquidity(IncreaseLiquidityParams params) external payable;
        function decreaseLiquidity(DecreaseLiquidityParams params) external payable;
        function collect(CollectParams params) external payable;
        function burn(uint256 tokenId) external payable;
        function refundETH() external payable;
        function unwrapWETH9(uint256 amountMinimum, address recipient) external payable;
        function sweepToken(address token, uint256 amountMinimum, address recipient) external payable;
        function createAndInitializePoolIfNecessary(address token0, address token1, uint24 fee, uint160 sqrtPriceX96) external payable;
        function permit(address spender, uint256 tokenId, uint256 deadline, uint8 v, bytes32 r, bytes32 s) external payable;
    }

    interface IPositionManager {
        function multicall(bytes[] data) external payable returns (bytes[] results);
        function modifyLiquidities(bytes unlockData, uint256 deadline) external payable;
        function initializePool((address,address,uint24,int24,address) key, uint160 sqrtPriceX96) external payable;
        function permit(address owner, ((address,uint160,uint48,uint48),address,uint256) permitSingle, bytes signature) external payable;
        function permitBatch(address owner, ((address,uint160,uint48,uint48)[],address,uint256) _permitBatch, bytes signature) external payable;
    }
}

use self::{INonfungiblePositionManager as V3, IPositionManager as V4};

fn bad(msg: impl Into<String>) -> Rejection {
    Rejection::new(codes::MALFORMED, msg)
}

fn decode<C: SolCall>(data: &[u8]) -> Result<C, Rejection> {
    C::abi_decode(data).map_err(|e| bad(format!("{}: {e}", C::SIGNATURE)))
}

/// A call to the v3 NonfungiblePositionManager.
pub fn inspect_v3(plan: &mut Plan<'_>, call: &Call) -> Verdict {
    let npm = call.to;
    plan.expect().transit.insert(npm);
    if !call.value.is_zero() {
        plan.spend(Address::ZERO, call.value);
    }
    let sel = call.selector().ok_or_else(|| bad("position manager call without selector"))?;
    if sel == V3::multicallCall::SELECTOR {
        let m: V3::multicallCall = decode(&call.data)?;
        if m.data.iter().any(|d| d.get(..4) == Some(&V3::multicallCall::SELECTOR[..])) {
            return Err(bad("nested multicall"));
        }
        for inner in m.data {
            v3_one(plan, npm, &inner)?;
        }
        return Ok(());
    }
    v3_one(plan, npm, &call.data)
}

fn v3_one(plan: &mut Plan<'_>, npm: Address, data: &[u8]) -> Verdict {
    let account = plan.account;
    let sel: [u8; 4] = data.get(..4).and_then(|s| s.try_into().ok()).ok_or_else(|| bad("call without selector"))?;
    match sel {
        s if s == V3::mintCall::SELECTOR => {
            let p = decode::<V3::mintCall>(data)?.params;
            filters::recipient(account, p.recipient, &[], "the new position's recipient")?;
            filters::deadline(plan.now, p.deadline, MAX_TX_DEADLINE, "deadline")?;
            plan.pool(v3_pool(plan.d.v3_factory, p.token0, p.token1, p.fee.to::<u32>()));
            plan.spend(p.token0, p.amount0Desired);
            plan.spend(p.token1, p.amount1Desired);
            plan.note(format!("v3 mint {}/{} fee {}", p.token0, p.token1, p.fee));
        }
        s if s == V3::increaseLiquidityCall::SELECTOR => {
            let p = decode::<V3::increaseLiquidityCall>(data)?.params;
            filters::deadline(plan.now, p.deadline, MAX_TX_DEADLINE, "deadline")?;
            plan.deferred_position_caps.push((p.amount0Desired, p.amount1Desired));
            plan.note(format!("v3 increase position {}", p.tokenId));
        }
        s if s == V3::decreaseLiquidityCall::SELECTOR => {
            let p = decode::<V3::decreaseLiquidityCall>(data)?.params;
            filters::deadline(plan.now, p.deadline, MAX_TX_DEADLINE, "deadline")?;
            plan.note(format!("v3 decrease position {}", p.tokenId));
        }
        s if s == V3::collectCall::SELECTOR => {
            let p = decode::<V3::collectCall>(data)?.params;
            // address(0) means the position manager itself (then unwrapped or swept to you).
            filters::recipient(account, p.recipient, &[Address::ZERO, npm], "collect recipient")?;
            plan.note(format!("v3 collect position {}", p.tokenId));
        }
        s if s == V3::burnCall::SELECTOR => {
            let p = decode::<V3::burnCall>(data)?;
            plan.expect().allow_outflow(Asset::Erc721 { token: npm, id: p.tokenId }, U256::from(1));
            plan.note(format!("v3 burn position {}", p.tokenId));
        }
        s if s == V3::refundETHCall::SELECTOR => {}
        s if s == V3::unwrapWETH9Call::SELECTOR => {
            let p = decode::<V3::unwrapWETH9Call>(data)?;
            filters::recipient(account, p.recipient, &[], "unwrap recipient")?;
        }
        s if s == V3::sweepTokenCall::SELECTOR => {
            let p = decode::<V3::sweepTokenCall>(data)?;
            filters::recipient(account, p.recipient, &[], "sweep recipient")?;
        }
        s if s == V3::createAndInitializePoolIfNecessaryCall::SELECTOR => {
            let p = decode::<V3::createAndInitializePoolIfNecessaryCall>(data)?;
            plan.pool(v3_pool(plan.d.v3_factory, p.token0, p.token1, p.fee.to::<u32>()));
            plan.note("create a v3 pool");
        }
        s => {
            return Err(Rejection::new(
                codes::SELECTOR,
                format!("position manager function 0x{} isn't one the interface uses", alloy::hex::encode(s)),
            ));
        }
    }
    Ok(())
}

/// A call to the v4 PositionManager (directly, or through the router's
/// `V4_POSITION_MANAGER_CALL`).
pub fn inspect_v4(plan: &mut Plan<'_>, call: &Call, allowed_hooks: &BTreeSet<Address>) -> Verdict {
    let pm = call.to;
    plan.expect().transit.insert(pm);
    if !call.value.is_zero() {
        plan.spend(Address::ZERO, call.value);
    }
    let sel = call.selector().ok_or_else(|| bad("position manager call without selector"))?;
    if sel == V4::multicallCall::SELECTOR {
        let m: V4::multicallCall = decode(&call.data)?;
        for inner in m.data {
            if inner.get(..4) == Some(&V4::multicallCall::SELECTOR[..]) {
                return Err(bad("nested multicall"));
            }
            v4_one(plan, pm, &inner, allowed_hooks)?;
        }
        return Ok(());
    }
    v4_one(plan, pm, &call.data, allowed_hooks)
}

fn v4_one(plan: &mut Plan<'_>, pm: Address, data: &[u8], allowed_hooks: &BTreeSet<Address>) -> Verdict {
    let account = plan.account;
    let sel: [u8; 4] = data.get(..4).and_then(|s| s.try_into().ok()).ok_or_else(|| bad("call without selector"))?;
    match sel {
        s if s == V4::modifyLiquiditiesCall::SELECTOR => {
            let c = decode::<V4::modifyLiquiditiesCall>(data)?;
            filters::deadline(plan.now, c.deadline, MAX_TX_DEADLINE, "deadline")?;
            v4::inspect_plan(plan, Executor::PositionManager { address: pm }, &c.unlockData, allowed_hooks)
        }
        s if s == V4::initializePoolCall::SELECTOR => {
            decode::<V4::initializePoolCall>(data)?;
            plan.note("initialize a v4 pool");
            Ok(())
        }
        // Permit2 signatures forwarded by the position manager: the spender must be it.
        s if s == V4::permitCall::SELECTOR => {
            let c = decode::<V4::permitCall>(data)?;
            if c.owner != account || c.permitSingle.1 != pm {
                return Err(Rejection::new(codes::APPROVAL, "a Permit2 permit not from you to the position manager"));
            }
            Ok(())
        }
        s if s == V4::permitBatchCall::SELECTOR => {
            let c = decode::<V4::permitBatchCall>(data)?;
            if c.owner != account || c._permitBatch.1 != pm {
                return Err(Rejection::new(codes::APPROVAL, "a Permit2 batch permit not from you to the position manager"));
            }
            Ok(())
        }
        s => Err(Rejection::new(
            codes::SELECTOR,
            format!("v4 position manager function 0x{} isn't one the interface uses", alloy::hex::encode(s)),
        )),
    }
}

/// The router's `V3_POSITION_MANAGER_PERMIT` (v3→v4 migration): an ERC-721 permit whose
/// spender must be the router itself.
pub fn check_v3_router_permit(plan: &mut Plan<'_>, router: Address, input: &[u8]) -> Verdict {
    let p = decode::<V3::permitCall>(input)?;
    if p.spender != router {
        return Err(Rejection::new(codes::APPROVAL, format!("a position permit for {}, not the router", p.spender)));
    }
    filters::deadline(plan.now, p.deadline, MAX_TX_DEADLINE, "permit deadline")?;
    plan.note(format!("permit the router on position {}", p.tokenId));
    Ok(())
}

/// The router's `V3_POSITION_MANAGER_CALL` (v3→v4 migration): only `decreaseLiquidity`,
/// `collect` (to the router or you) and `burn`, as the router itself allows.
pub fn check_v3_router_call(plan: &mut Plan<'_>, router: Address, input: &[u8]) -> Verdict {
    let account = plan.account;
    let npm = plan.d.v3_position_manager;
    let sel: [u8; 4] = input.get(..4).and_then(|s| s.try_into().ok()).ok_or_else(|| bad("call without selector"))?;
    match sel {
        s if s == V3::decreaseLiquidityCall::SELECTOR => {
            decode::<V3::decreaseLiquidityCall>(input)?;
        }
        s if s == V3::collectCall::SELECTOR => {
            let p = decode::<V3::collectCall>(input)?.params;
            filters::recipient(account, p.recipient, &[router], "collect recipient")?;
        }
        s if s == V3::burnCall::SELECTOR => {
            let p = decode::<V3::burnCall>(input)?;
            plan.expect().allow_outflow(Asset::Erc721 { token: npm, id: p.tokenId }, U256::from(1));
        }
        _ => return Err(Rejection::new(codes::SELECTOR, "a v3 position call the router doesn't allow")),
    }
    // Migrations move both tokens through the router into the v4 PoolManager.
    plan.deferred_position_caps.push((U256::ZERO, U256::ZERO));
    Ok(())
}

/// Encodes a v3 multicall (tests and examples).
pub fn encode_v3_multicall(calls: Vec<Vec<u8>>) -> Vec<u8> {
    V3::multicallCall { data: calls.into_iter().map(Bytes::from).collect() }.abi_encode()
}
