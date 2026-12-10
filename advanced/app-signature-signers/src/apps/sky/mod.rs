//! Sky (app.sky.money): upgrades (DAI → USDS, MKR → SKY), savings (sUSDS, stUSDS), the USDC
//! PSM, rewards farms, the Staking Engine (`LockstakeEngine`), and PSM3 swaps on layer 2s.
//!
//! | Request | Rules |
//! |---|---|
//! | `DaiUsds.daiToUsds` / `usdsToDai`, `MkrSky.mkrToSky` | `usr` is you; you pay at most `wad` / `mkrAmt` |
//! | USDC PSM wrapper `sellGem` / `buyGem` | `usr` is you; you pay at most `gemAmt` USDC, or its USDS value plus 0.1% |
//! | sUSDS, stUSDS `deposit` / `mint` (with or without referral), `withdraw`, `redeem` | receiver and owner are you |
//! | Rewards farm `stake`, `withdraw`, `getReward`, `exit` | a listed farm; you pay at most `amount` |
//! | Staking Engine `open`, `lock`, `free`, `freeNoFee`, `draw`, `wipe`, `wipeAll`, `selectFarm`, `selectVoteDelegate`, `getReward`, `nope`, `multicall` | `owner` and `to` are you; farms are the engine's; `hope` refused |
//! | PSM3 `swapExactIn` / `swapExactOut` (Base, Arbitrum, Optimism, Unichain) | USDC, USDS, sUSDS only; receiver is you |
//! | ERC-20 `approve`, EIP-712 `Permit` | spender is one of the contracts above |

pub mod addresses;
pub mod savings;

use {
    crate::{
        filters::{self, typed_data},
        policy::{AppPolicy, Inspection, Rejection, Verdict, codes},
        request::{Action, Call, Request, TypedDataRequest},
        simulate::{Asset, SimulationResult},
    },
    addresses::{Deployment, Lockstake},
    alloy::{
        primitives::{Address, U256},
        sol,
        sol_types::SolCall,
    },
    std::sync::Arc,
};

sol! {
    /// `DaiUsds` (https://github.com/sky-ecosystem/usds, `src/DaiUsds.sol`).
    interface IDaiUsds {
        function daiToUsds(address usr, uint256 wad) external;
        function usdsToDai(address usr, uint256 wad) external;
    }

    /// `MkrSky` (https://github.com/sky-ecosystem/sky, `src/MkrSky.sol`).
    interface IMkrSky {
        function mkrToSky(address usr, uint256 mkrAmt) external;
    }

    /// `UsdsPsmWrapper` (https://github.com/sky-ecosystem/usds-wrappers).
    interface IUsdsPsmWrapper {
        function sellGem(address usr, uint256 gemAmt) external returns (uint256);
        function buyGem(address usr, uint256 gemAmt) external returns (uint256);
    }

    /// `LockstakeEngine` (https://github.com/sky-ecosystem/lockstake, `src/LockstakeEngine.sol`).
    interface ILockstakeEngine {
        function open(uint256 index) external returns (address);
        function lock(address owner, uint256 index, uint256 wad, uint16 ref) external;
        function free(address owner, uint256 index, address to, uint256 wad) external returns (uint256);
        function freeNoFee(address owner, uint256 index, address to, uint256 wad) external;
        function draw(address owner, uint256 index, address to, uint256 wad) external;
        function wipe(address owner, uint256 index, uint256 wad) external;
        function wipeAll(address owner, uint256 index) external returns (uint256);
        function selectVoteDelegate(address owner, uint256 index, address voteDelegate) external;
        function selectFarm(address owner, uint256 index, address farm, uint16 ref) external;
        function getReward(address owner, uint256 index, address farm, address to) external returns (uint256);
        function hope(address owner, uint256 index, address usr) external;
        function nope(address owner, uint256 index, address usr) external;
        function multicall(bytes[] data) external returns (bytes[]);
    }
}

/// Longest a permit may stay valid.
pub const MAX_PERMIT_DEADLINE: u64 = 24 * 3600;

pub struct Sky;

pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>> {
    Ok(Arc::new(Sky))
}

fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection::new(code, msg)
}

fn bad(e: alloy::sol_types::Error) -> Rejection {
    reject(codes::MALFORMED, e.to_string())
}

fn erc20(token: Address) -> Asset {
    Asset::Erc20 { token }
}

/// USDC (6 decimals) to USDS (18 decimals), plus 0.1% for the PSM's `tout` fee.
fn usds_for_gem(gem: U256) -> U256 {
    let usds = gem.saturating_mul(U256::from(10u64.pow(12)));
    usds.saturating_add(usds / U256::from(1000))
}

fn inspect_call(d: &Deployment, insp: &mut Inspection, account: Address, call: &Call) -> Verdict {
    let me = |who: Address, what: &str| filters::recipient(account, who, &[], what);
    let data = &call.data;
    if Some(call.to) == d.dai_usds {
        filters::no_value(call)?;
        let (token, usr, wad) = match call.selector().unwrap_or_default() {
            s if s == IDaiUsds::daiToUsdsCall::SELECTOR => {
                let c = IDaiUsds::daiToUsdsCall::abi_decode(data).map_err(bad)?;
                (d.dai, c.usr, c.wad)
            }
            s if s == IDaiUsds::usdsToDaiCall::SELECTOR => {
                let c = IDaiUsds::usdsToDaiCall::abi_decode(data).map_err(bad)?;
                (d.usds, c.usr, c.wad)
            }
            _ => return filters::selector(call, &[]),
        };
        me(usr, "conversion receiver")?;
        insp.expect.allow_outflow(erc20(token), wad);
        insp.note(format!("convert {wad} of {token}"));
        return Ok(());
    }
    if Some(call.to) == d.mkr_sky {
        filters::no_value(call)?;
        filters::selector(call, &[IMkrSky::mkrToSkyCall::SELECTOR])?;
        let c = IMkrSky::mkrToSkyCall::abi_decode(data).map_err(bad)?;
        me(c.usr, "SKY receiver")?;
        insp.expect.allow_outflow(erc20(d.mkr), c.mkrAmt);
        insp.expect.counterparties.insert(call.to);
        insp.note(format!("upgrade {} MKR to SKY", c.mkrAmt));
        return Ok(());
    }
    if let Some((wrapper, gem, pocket, lite_psm)) = d.psm_wrapper.filter(|p| p.0 == call.to) {
        filters::no_value(call)?;
        match call.selector().unwrap_or_default() {
            s if s == IUsdsPsmWrapper::sellGemCall::SELECTOR => {
                let c = IUsdsPsmWrapper::sellGemCall::abi_decode(data).map_err(bad)?;
                me(c.usr, "USDS receiver")?;
                insp.expect.allow_outflow(erc20(gem), c.gemAmt);
                insp.note(format!("swap {} USDC for USDS", c.gemAmt));
            }
            s if s == IUsdsPsmWrapper::buyGemCall::SELECTOR => {
                let c = IUsdsPsmWrapper::buyGemCall::abi_decode(data).map_err(bad)?;
                me(c.usr, "USDC receiver")?;
                insp.expect.allow_outflow(erc20(d.usds), usds_for_gem(c.gemAmt));
                insp.note(format!("swap USDS for {} USDC", c.gemAmt));
            }
            _ => return filters::selector(call, &[]),
        }
        insp.expect.counterparties.extend([wrapper, pocket, lite_psm]);
        return Ok(());
    }
    // Vault shares are ERC-20s too: an `approve` on a vault is an approval (checked below).
    if let Some(v) = d.savings(call.to).filter(|_| filters::tokens::decode_approval(call).is_none()) {
        return savings::inspect_savings(insp, account, v, call);
    }
    if let Some(f) = d.farm(call.to) {
        return savings::inspect_farm(insp, f, call);
    }
    if let Some(l) = d.lockstake.as_ref().filter(|l| l.engine == call.to) {
        filters::no_value(call)?;
        return inspect_lockstake(l, insp, account, data, 0);
    }
    if let Some(p) = d.psm3.as_ref().filter(|p| p.psm == call.to) {
        return savings::inspect_psm3(insp, account, p, call);
    }
    match filters::tokens::check_approval(call, &d.spenders().into_iter().collect())? {
        Some(a) => {
            insp.note(format!("approve {} on {}", a.spender(), call.to));
            Ok(())
        }
        None => Err(reject(codes::CONTRACT, format!("{} isn't a Sky contract, and the call isn't an approval", call.to))),
    }
}

/// A Staking Engine call (or `multicall` of them): every position is yours, and every payout
/// goes to you.
fn inspect_lockstake(l: &Lockstake, insp: &mut Inspection, account: Address, data: &[u8], depth: u8) -> Verdict {
    let me = |who: Address, what: &str| filters::recipient(account, who, &[], what);
    let farm = |f: Address| {
        if l.farms.contains(&f) || f == Address::ZERO {
            Ok(())
        } else {
            Err(reject(codes::CONTRACT, format!("{f} isn't a Staking Engine farm")))
        }
    };
    use ILockstakeEngine as E;
    let sel: [u8; 4] = data.get(..4).and_then(|s| s.try_into().ok()).unwrap_or_default();
    // SKY delegated to a vote delegate is locked in the Chief.
    insp.expect.counterparties.extend([l.engine, l.chief]);
    match sel {
        s if s == E::openCall::SELECTOR => {
            insp.note("open a Staking Engine position");
        }
        s if s == E::lockCall::SELECTOR => {
            let c = E::lockCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            insp.expect.allow_outflow(erc20(l.sky), c.wad);
            insp.note(format!("stake {} SKY", c.wad));
        }
        s if s == E::freeCall::SELECTOR => {
            let c = E::freeCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            me(c.to, "SKY receiver")?;
        }
        s if s == E::freeNoFeeCall::SELECTOR => {
            let c = E::freeNoFeeCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            me(c.to, "SKY receiver")?;
        }
        s if s == E::drawCall::SELECTOR => {
            let c = E::drawCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            me(c.to, "USDS receiver")?;
            insp.note(format!("borrow {} USDS", c.wad));
        }
        s if s == E::wipeCall::SELECTOR => {
            let c = E::wipeCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            insp.expect.allow_outflow(erc20(l.usds), c.wad);
        }
        s if s == E::wipeAllCall::SELECTOR => {
            let c = E::wipeAllCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            // The whole debt of your own position, which only the engine can take.
            insp.expect.allow_outflow(erc20(l.usds), U256::MAX);
        }
        s if s == E::selectVoteDelegateCall::SELECTOR => {
            let c = E::selectVoteDelegateCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            insp.note(format!("delegate votes to {}", c.voteDelegate));
        }
        s if s == E::selectFarmCall::SELECTOR => {
            let c = E::selectFarmCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            farm(c.farm)?;
            insp.expect.counterparties.insert(c.farm);
        }
        s if s == E::getRewardCall::SELECTOR => {
            let c = E::getRewardCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
            farm(c.farm)?;
            me(c.to, "reward receiver")?;
        }
        s if s == E::nopeCall::SELECTOR => {
            let c = E::nopeCall::abi_decode(data).map_err(bad)?;
            me(c.owner, "position owner")?;
        }
        s if s == E::multicallCall::SELECTOR && depth == 0 => {
            let c = E::multicallCall::abi_decode(data).map_err(bad)?;
            for inner in &c.data {
                inspect_lockstake(l, insp, account, inner, depth + 1)?;
            }
        }
        // `hope` lets another address manage (and empty) your position.
        _ => return Err(reject(codes::SELECTOR, format!("Staking Engine selector 0x{}", alloy::hex::encode(sel)))),
    }
    Ok(())
}

fn inspect_typed_data(d: &Deployment, req: &Request, td: &TypedDataRequest) -> Result<Inspection, Rejection> {
    let mut insp = Inspection::default();
    if let Some(p) = typed_data::erc20_permit(td)? {
        typed_data::check_domain(td, req.chain_id, &[p.token])?;
        typed_data::check_erc20_permit(&p, req.account, req.now, &d.spenders(), MAX_PERMIT_DEADLINE)?;
        insp.note(format!("permit {} of {} to {}", p.value, p.token, p.spender));
        return Ok(insp);
    }
    Err(reject(codes::TYPED_DATA, format!("Sky never asks to sign {}", td.primary_type())))
}

impl AppPolicy for Sky {
    fn id(&self) -> &'static str {
        "sky"
    }

    fn chains(&self) -> Vec<u64> {
        addresses::CHAINS.to_vec()
    }

    fn inspect(&self, req: &Request) -> Result<Inspection, Rejection> {
        let d = addresses::deployment(req.chain_id).ok_or_else(|| reject(codes::CHAIN, "no Sky deployment"))?;
        match &req.action {
            Action::Transactions { calls } => {
                let mut insp = Inspection { simulate: true, ..Default::default() };
                insp.expect.spenders.extend(d.spenders());
                for call in calls {
                    inspect_call(&d, &mut insp, req.account, call)?;
                }
                Ok(insp)
            }
            Action::TypedData(td) => inspect_typed_data(&d, req, td),
            _ => Err(reject(codes::UNSUPPORTED, "not a transaction or typed data")),
        }
    }

    /// The shared flow checks, with lsSKY set aside: the engine mints it to your urn (a
    /// per-position contract whose address isn't in the request) or its farm.
    fn evaluate(&self, req: &Request, insp: &Inspection, sim: &SimulationResult) -> Verdict {
        let mut sim = sim.clone();
        if let Some(l) = addresses::deployment(req.chain_id).and_then(|d| d.lockstake) {
            for (who, m) in sim.deltas.iter_mut() {
                if *who != req.account {
                    m.remove(&erc20(l.lssky));
                }
            }
        }
        filters::flows::check(req.account, &insp.expect, &sim)
    }
}

#[cfg(test)]
mod tests;
