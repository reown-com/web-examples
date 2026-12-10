//! From call trees to asset changes, approvals and called contracts.
//!
//! Sources, per asset:
//! - native: the `value` of every `CALL` / `CREATE` / `CREATE2` / `SELFDESTRUCT` frame that ran
//!   (a `DELEGATECALL` or `STATICCALL` moves no value);
//! - ERC-20 / ERC-721: `Transfer` logs (3 topics: ERC-20, 4 topics: ERC-721);
//! - ERC-1155: `TransferSingle` / `TransferBatch`;
//! - the chain's wrapped native token: also `Deposit` / `Withdrawal` (WETH9 emits no `Transfer`
//!   on wrap and unwrap), only from that one contract.
//!
//! Approvals: ERC-20 and ERC-721 `Approval`, `ApprovalForAll`, and Permit2's own `Approval` and
//! `Permit` (only from the Permit2 contract).
//!
//! Frames that reverted are dropped with their subtrees: their value and logs were rolled back.
//! Logs are what token contracts say happened. A token that lies in its events, or moves value
//! without them, isn't seen here (see GUARANTEES.md).

use {
    super::{ApprovalChange, ApprovalKind, Asset, CalledContract, Frame, SimulationResult},
    crate::chains::PERMIT2,
    alloy::{
        primitives::{Address, B256, I256, U256, keccak256},
        sol_types::SolValue as _,
    },
    std::collections::BTreeMap,
};

struct Topics {
    transfer: B256,
    approval: B256,
    approval_for_all: B256,
    transfer_single: B256,
    transfer_batch: B256,
    deposit: B256,
    withdrawal: B256,
    permit2_approval: B256,
    permit2_permit: B256,
}

fn topics() -> &'static Topics {
    static T: std::sync::OnceLock<Topics> = std::sync::OnceLock::new();
    T.get_or_init(|| Topics {
        transfer: keccak256("Transfer(address,address,uint256)"),
        approval: keccak256("Approval(address,address,uint256)"),
        approval_for_all: keccak256("ApprovalForAll(address,address,bool)"),
        transfer_single: keccak256("TransferSingle(address,address,address,uint256,uint256)"),
        transfer_batch: keccak256("TransferBatch(address,address,address,uint256[],uint256[])"),
        deposit: keccak256("Deposit(address,uint256)"),
        withdrawal: keccak256("Withdrawal(address,uint256)"),
        permit2_approval: keccak256("Approval(address,address,address,uint160,uint48)"),
        permit2_permit: keccak256("Permit(address,address,address,uint160,uint48,uint48)"),
    })
}

fn topic_address(t: &B256) -> Address {
    Address::from_word(*t)
}

#[derive(Default)]
struct Acc {
    deltas: BTreeMap<Address, BTreeMap<Asset, I256>>,
    approvals: Vec<ApprovalChange>,
    calls: Vec<CalledContract>,
    created: Vec<Address>,
}

impl Acc {
    fn add(&mut self, who: Address, asset: Asset, amount: I256) {
        // Mints and burns: the zero address is neither a gainer nor a loser.
        if who == Address::ZERO || amount.is_zero() {
            return;
        }
        *self
            .deltas
            .entry(who)
            .or_default()
            .entry(asset)
            .or_insert(I256::ZERO) += amount;
    }

    fn transfer(&mut self, from: Address, to: Address, asset: Asset, amount: U256) {
        let Ok(amount) = I256::try_from(amount) else {
            // Larger than any real balance: record it as the maximum so a policy refuses it.
            self.add(from, asset, I256::MIN);
            self.add(to, asset, I256::MAX);
            return;
        };
        self.add(from, asset, -amount);
        self.add(to, asset, amount);
    }
}

/// Derives a [`SimulationResult`] (without `success` / `revert_reason`, which the backend sets)
/// from the call trees of a bundle, in order.
pub fn extract(frames: &[Frame], wrapped_native: Option<Address>) -> SimulationResult {
    let mut acc = Acc::default();
    for frame in frames {
        walk(frame, 0, wrapped_native, &mut acc);
    }
    for m in acc.deltas.values_mut() {
        m.retain(|_, d| !d.is_zero());
    }
    acc.deltas.retain(|_, m| !m.is_empty());
    SimulationResult {
        success: true,
        revert_reason: None,
        deltas: acc.deltas,
        approvals: acc.approvals,
        calls: acc.calls,
        created: acc.created,
    }
}

fn walk(frame: &Frame, depth: usize, wrapped_native: Option<Address>, acc: &mut Acc) {
    if frame.error.is_some() {
        return;
    }
    let kind = frame.kind.to_ascii_uppercase();
    let to = frame.to.unwrap_or_default();
    let value = frame.value.unwrap_or_default();
    let moves_value = matches!(
        kind.as_str(),
        "CALL" | "CREATE" | "CREATE2" | "SELFDESTRUCT"
    );
    if moves_value && !value.is_zero() {
        acc.transfer(frame.from, to, Asset::Native, value);
    }
    if matches!(kind.as_str(), "CREATE" | "CREATE2") {
        acc.created.push(to);
    }
    acc.calls.push(CalledContract {
        depth,
        kind,
        from: frame.from,
        to,
        selector: frame.input.get(..4).map(|s| s.try_into().expect("4 bytes")),
        value,
    });
    // geth's callTracer lists a frame's own logs; logs of subcalls are on the subcalls. The order
    // between them doesn't matter for net deltas.
    for log in &frame.logs {
        apply_log(log, wrapped_native, acc);
    }
    for call in &frame.calls {
        walk(call, depth + 1, wrapped_native, acc);
    }
}

fn apply_log(log: &super::FrameLog, wrapped_native: Option<Address>, acc: &mut Acc) {
    let t = topics();
    let Some(topic0) = log.topics.first() else {
        return;
    };
    let token = log.address;
    let word =
        |i: usize| -> Option<U256> { log.data.get(i * 32..(i + 1) * 32).map(U256::from_be_slice) };
    if *topic0 == t.transfer {
        match log.topics.len() {
            3 => {
                if let Some(amount) = word(0) {
                    acc.transfer(
                        topic_address(&log.topics[1]),
                        topic_address(&log.topics[2]),
                        Asset::Erc20 { token },
                        amount,
                    );
                }
            }
            4 => {
                let id = U256::from_be_bytes(log.topics[3].0);
                acc.transfer(
                    topic_address(&log.topics[1]),
                    topic_address(&log.topics[2]),
                    Asset::Erc721 { token, id },
                    U256::from(1),
                );
            }
            _ => {}
        }
    } else if *topic0 == t.transfer_single && log.topics.len() == 4 {
        if let (Some(id), Some(amount)) = (word(0), word(1)) {
            acc.transfer(
                topic_address(&log.topics[2]),
                topic_address(&log.topics[3]),
                Asset::Erc1155 { token, id },
                amount,
            );
        }
    } else if *topic0 == t.transfer_batch && log.topics.len() == 4 {
        if let Ok((ids, values)) = <(Vec<U256>, Vec<U256>)>::abi_decode_params(&log.data) {
            for (id, amount) in ids.into_iter().zip(values) {
                acc.transfer(
                    topic_address(&log.topics[2]),
                    topic_address(&log.topics[3]),
                    Asset::Erc1155 { token, id },
                    amount,
                );
            }
        }
    } else if Some(token) == wrapped_native && *topic0 == t.deposit && log.topics.len() == 2 {
        if let Some(amount) = word(0) {
            acc.transfer(
                Address::ZERO,
                topic_address(&log.topics[1]),
                Asset::Erc20 { token },
                amount,
            );
        }
    } else if Some(token) == wrapped_native && *topic0 == t.withdrawal && log.topics.len() == 2 {
        if let Some(amount) = word(0) {
            acc.transfer(
                topic_address(&log.topics[1]),
                Address::ZERO,
                Asset::Erc20 { token },
                amount,
            );
        }
    } else if *topic0 == t.approval {
        match log.topics.len() {
            3 => acc.approvals.push(ApprovalChange {
                kind: ApprovalKind::Erc20,
                contract: token,
                token: Some(token),
                owner: topic_address(&log.topics[1]),
                spender: topic_address(&log.topics[2]),
                amount: word(0).unwrap_or_default(),
            }),
            4 => acc.approvals.push(ApprovalChange {
                kind: ApprovalKind::Erc721,
                contract: token,
                token: Some(token),
                owner: topic_address(&log.topics[1]),
                spender: topic_address(&log.topics[2]),
                amount: U256::from_be_bytes(log.topics[3].0),
            }),
            _ => {}
        }
    } else if *topic0 == t.approval_for_all && log.topics.len() == 3 {
        acc.approvals.push(ApprovalChange {
            kind: ApprovalKind::ForAll,
            contract: token,
            token: Some(token),
            owner: topic_address(&log.topics[1]),
            spender: topic_address(&log.topics[2]),
            amount: word(0)
                .map(|w| {
                    if w.is_zero() {
                        U256::ZERO
                    } else {
                        U256::from(1)
                    }
                })
                .unwrap_or_default(),
        });
    } else if token == PERMIT2
        && (*topic0 == t.permit2_approval || *topic0 == t.permit2_permit)
        && log.topics.len() == 4
    {
        acc.approvals.push(ApprovalChange {
            kind: ApprovalKind::Permit2,
            contract: token,
            token: Some(topic_address(&log.topics[2])),
            owner: topic_address(&log.topics[1]),
            spender: topic_address(&log.topics[3]),
            amount: word(0).unwrap_or_default(),
        });
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::simulate::FrameLog,
        alloy::primitives::{Bytes, address},
    };

    const USER: Address = address!("1111111111111111111111111111111111111111");
    const POOL: Address = address!("2222222222222222222222222222222222222222");
    const TOKEN: Address = address!("3333333333333333333333333333333333333333");
    const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");

    fn word(v: u64) -> Bytes {
        Bytes::from(U256::from(v).to_be_bytes::<32>().to_vec())
    }

    fn transfer(token: Address, from: Address, to: Address, amount: u64) -> FrameLog {
        FrameLog {
            address: token,
            topics: vec![topics().transfer, from.into_word(), to.into_word()],
            data: word(amount),
        }
    }

    #[test]
    fn erc20_and_native_deltas_net_out() {
        let frame = Frame {
            kind: "CALL".into(),
            from: USER,
            to: Some(POOL),
            value: Some(U256::from(5)),
            logs: vec![
                transfer(TOKEN, POOL, USER, 100),
                transfer(TOKEN, USER, POOL, 40),
            ],
            ..Default::default()
        };
        let r = extract(&[frame], None);
        assert_eq!(r.delta(USER, Asset::Native), I256::try_from(-5).unwrap());
        assert_eq!(r.delta(POOL, Asset::Native), I256::try_from(5).unwrap());
        assert_eq!(
            r.delta(USER, Asset::Erc20 { token: TOKEN }),
            I256::try_from(60).unwrap()
        );
    }

    #[test]
    fn reverted_frames_and_delegatecall_value_are_ignored() {
        let frame = Frame {
            kind: "CALL".into(),
            from: USER,
            to: Some(POOL),
            calls: vec![
                Frame {
                    kind: "CALL".into(),
                    from: POOL,
                    to: Some(TOKEN),
                    value: Some(U256::from(9)),
                    error: Some("revert".into()),
                    logs: vec![transfer(TOKEN, POOL, USER, 1)],
                    ..Default::default()
                },
                Frame {
                    kind: "DELEGATECALL".into(),
                    from: POOL,
                    to: Some(TOKEN),
                    value: Some(U256::from(9)),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let r = extract(&[frame], None);
        assert!(r.deltas.is_empty());
        assert_eq!(r.delegatecalls().count(), 1);
    }

    #[test]
    fn weth_deposit_only_from_the_wrapped_native_contract() {
        let deposit = |addr| FrameLog {
            address: addr,
            topics: vec![topics().deposit, USER.into_word()],
            data: word(7),
        };
        let r = extract(
            &[Frame {
                kind: "CALL".into(),
                from: USER,
                to: Some(WETH),
                logs: vec![deposit(WETH), deposit(TOKEN)],
                ..Default::default()
            }],
            Some(WETH),
        );
        assert_eq!(
            r.delta(USER, Asset::Erc20 { token: WETH }),
            I256::try_from(7).unwrap()
        );
        assert_eq!(r.delta(USER, Asset::Erc20 { token: TOKEN }), I256::ZERO);
    }

    #[test]
    fn approvals_for_all_and_permit2() {
        let afa = FrameLog {
            address: TOKEN,
            topics: vec![
                topics().approval_for_all,
                USER.into_word(),
                POOL.into_word(),
            ],
            data: word(1),
        };
        let p2 = FrameLog {
            address: PERMIT2,
            topics: vec![
                topics().permit2_approval,
                USER.into_word(),
                TOKEN.into_word(),
                POOL.into_word(),
            ],
            data: Bytes::from([word(3).to_vec(), word(0).to_vec()].concat()),
        };
        let fake_p2 = FrameLog {
            address: TOKEN,
            ..p2.clone()
        };
        let r = extract(
            &[Frame {
                kind: "CALL".into(),
                from: USER,
                to: Some(TOKEN),
                logs: vec![afa, p2, fake_p2],
                ..Default::default()
            }],
            None,
        );
        assert_eq!(r.approvals.len(), 2);
        assert_eq!(r.approvals[0].kind, ApprovalKind::ForAll);
        assert!(r.approvals[0].grants());
        assert_eq!(r.approvals[1].kind, ApprovalKind::Permit2);
        assert_eq!(r.approvals[1].token, Some(TOKEN));
    }
}
