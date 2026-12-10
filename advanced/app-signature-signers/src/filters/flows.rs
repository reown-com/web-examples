//! The simulation checks every app gets by default.
//!
//! Given what the static inspection expects ([`Expectations`]), the simulated outcome must show:
//! 1. success: every call ran without reverting;
//! 2. the sender loses only assets the inspection allowed, each within its cap;
//! 3. nobody but the sender, expected counterparties and capped fee recipients gains anything;
//! 4. transit contracts (routers) don't end up holding the user's funds;
//! 5. the sender grants approvals only to expected spenders.

use {
    crate::{
        policy::{Expectations, Rejection, Verdict, codes},
        simulate::{Asset, SimulationResult},
    },
    alloy::primitives::{Address, I256, U256},
};

fn flow(msg: impl Into<String>) -> Rejection {
    Rejection::new(codes::UNEXPECTED_FLOW, msg)
}

pub fn check(sender: Address, expect: &Expectations, sim: &SimulationResult) -> Verdict {
    if !sim.success {
        return Err(Rejection::new(
            codes::SIMULATION_FAILED,
            sim.revert_reason
                .clone()
                .unwrap_or_else(|| "the transaction reverts".into()),
        ));
    }
    // 2. What the sender loses.
    if let Some(losses) = sim.deltas.get(&sender) {
        for (asset, delta) in losses.iter().filter(|(_, d)| d.is_negative()) {
            let lost = delta.unsigned_abs();
            match expect.max_outflow.get(asset) {
                Some(cap) if lost <= *cap => {}
                Some(cap) => {
                    return Err(flow(format!(
                        "you'd lose {lost} of {asset:?}, more than the {cap} expected"
                    )));
                }
                None => {
                    return Err(flow(format!(
                        "you'd lose {lost} of {asset:?}, which this request shouldn't touch"
                    )));
                }
            }
        }
    }
    // 3 and 4. Who gains.
    for (who, asset, gain) in sim.gainers() {
        if who == sender {
            continue;
        }
        if expect.transit.contains(&who) {
            return Err(flow(format!(
                "{who} would keep {gain} of {asset:?}: funds left in a router can be taken by anyone"
            )));
        }
        if expect.counterparties.contains(&who) {
            continue;
        }
        if let Some(bps) = expect.fee_recipients.get(&who) {
            check_fee(sender, who, asset, gain, *bps, sim)?;
            continue;
        }
        return Err(flow(format!(
            "{who} would receive {gain} of {asset:?}, and isn't part of this app"
        )));
    }
    // 5. Approvals the sender grants.
    for a in sim
        .approvals
        .iter()
        .filter(|a| a.owner == sender && a.grants())
    {
        if !expect.spenders.contains(&a.spender) {
            return Err(Rejection::new(
                codes::APPROVAL,
                format!(
                    "the transaction approves {} on {}, which isn't one of the app's contracts",
                    a.spender, a.contract
                ),
            ));
        }
    }
    Ok(())
}

fn check_fee(
    sender: Address,
    who: Address,
    asset: Asset,
    fee: I256,
    bps: u32,
    sim: &SimulationResult,
) -> Verdict {
    let received = sim.delta(sender, asset);
    if !received.is_positive() {
        return Err(flow(format!(
            "{who} takes a fee of {fee} in {asset:?}, which you don't receive"
        )));
    }
    let fee = fee.unsigned_abs();
    let total = fee + received.unsigned_abs();
    // fee / total <= bps / 10_000, rounded in the user's favour by one unit.
    if fee * U256::from(10_000) > total * U256::from(bps) + U256::from(10_000) {
        return Err(flow(format!(
            "{who} takes {fee} of {total} {asset:?}, more than {bps} bps"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::simulate::{ApprovalChange, ApprovalKind},
        alloy::primitives::address,
        std::collections::BTreeMap,
    };

    const USER: Address = address!("1111111111111111111111111111111111111111");
    const POOL: Address = address!("2222222222222222222222222222222222222222");
    const ROUTER: Address = address!("6666666666666666666666666666666666666666");
    const FEE: Address = address!("7777777777777777777777777777777777777777");
    const EVIL: Address = address!("5555555555555555555555555555555555555555");
    const A: Asset = Asset::Erc20 {
        token: address!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
    };
    const B: Asset = Asset::Erc20 {
        token: address!("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
    };

    fn i(v: i64) -> I256 {
        I256::try_from(v).unwrap()
    }

    fn sim(deltas: &[(Address, Asset, i64)]) -> SimulationResult {
        let mut m: BTreeMap<Address, BTreeMap<Asset, I256>> = BTreeMap::new();
        for (who, a, d) in deltas {
            m.entry(*who).or_default().insert(*a, i(*d));
        }
        SimulationResult {
            success: true,
            deltas: m,
            ..Default::default()
        }
    }

    fn swap_expectations() -> Expectations {
        let mut e = Expectations::default();
        e.counterparties.insert(POOL);
        e.transit.insert(ROUTER);
        e.spenders.insert(ROUTER);
        e.allow_outflow(A, U256::from(100));
        e.fee_recipients.insert(FEE, 25);
        e
    }

    #[test]
    fn a_plain_swap_passes() {
        let s = sim(&[
            (USER, A, -100),
            (POOL, A, 100),
            (POOL, B, -50),
            (USER, B, 50),
        ]);
        assert!(check(USER, &swap_expectations(), &s).is_ok());
    }

    #[test]
    fn overspending_or_touching_other_assets_fails() {
        let s = sim(&[(USER, A, -101), (POOL, A, 101)]);
        assert_eq!(
            check(USER, &swap_expectations(), &s).unwrap_err().code,
            codes::UNEXPECTED_FLOW
        );
        let s = sim(&[(USER, B, -1), (POOL, B, 1)]);
        assert!(check(USER, &swap_expectations(), &s).is_err());
    }

    #[test]
    fn third_party_gains_fail() {
        let s = sim(&[(USER, A, -100), (EVIL, A, 100)]);
        assert!(check(USER, &swap_expectations(), &s).is_err());
    }

    #[test]
    fn routers_must_not_keep_funds() {
        let s = sim(&[(USER, A, -100), (ROUTER, A, 100)]);
        assert!(check(USER, &swap_expectations(), &s).is_err());
    }

    #[test]
    fn fees_are_capped() {
        // 25 bps of 10_000 is 25.
        let ok = sim(&[
            (USER, A, -100),
            (POOL, A, 100),
            (POOL, B, -10_000),
            (USER, B, 9_975),
            (FEE, B, 25),
        ]);
        assert!(check(USER, &swap_expectations(), &ok).is_ok());
        let greedy = sim(&[
            (USER, A, -100),
            (POOL, A, 100),
            (POOL, B, -10_000),
            (USER, B, 9_000),
            (FEE, B, 1_000),
        ]);
        assert!(check(USER, &swap_expectations(), &greedy).is_err());
    }

    #[test]
    fn approvals_to_strangers_fail_and_reverts_fail() {
        let mut s = sim(&[]);
        s.approvals.push(ApprovalChange {
            kind: ApprovalKind::ForAll,
            contract: POOL,
            token: None,
            owner: USER,
            spender: EVIL,
            amount: U256::from(1),
        });
        assert_eq!(
            check(USER, &swap_expectations(), &s).unwrap_err().code,
            codes::APPROVAL
        );
        let reverted = SimulationResult {
            success: false,
            ..Default::default()
        };
        assert_eq!(
            check(USER, &swap_expectations(), &reverted)
                .unwrap_err()
                .code,
            codes::SIMULATION_FAILED
        );
    }
}
