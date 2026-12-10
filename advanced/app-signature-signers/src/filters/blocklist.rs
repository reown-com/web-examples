//! Addresses the service never signs for: as the account, as a contract called, anywhere in
//! typed data, or as anyone gaining value or approvals in the simulation.
//!
//! Configured with `BLOCKLIST` (comma-separated addresses). A production deployment would load a
//! sanctions list and the app's own abuse list here, and refresh it.

use {
    crate::{
        filters::typed_data::addresses_in,
        policy::{Rejection, Verdict, codes},
        request::{Action, Request},
        simulate::SimulationResult,
    },
    alloy::primitives::Address,
    std::{collections::BTreeSet, str::FromStr},
};

#[derive(Debug, Clone, Default)]
pub struct Blocklist(BTreeSet<Address>);

impl Blocklist {
    pub fn new(addresses: impl IntoIterator<Item = Address>) -> Self {
        Self(addresses.into_iter().collect())
    }

    pub fn parse(list: &str) -> anyhow::Result<Self> {
        list.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Address::from_str(s).map_err(|e| anyhow::anyhow!("BLOCKLIST entry {s}: {e}")))
            .collect::<anyhow::Result<BTreeSet<_>>>()
            .map(Self)
    }

    fn hit(&self, a: Address, what: &str) -> Verdict {
        if self.0.contains(&a) {
            Err(Rejection::new(
                codes::BLOCKLISTED,
                format!("{what} {a} is blocklisted"),
            ))
        } else {
            Ok(())
        }
    }

    /// Before simulation: the account, called contracts, every address in typed data.
    pub fn check_request(&self, req: &Request) -> Verdict {
        self.hit(req.account, "the account")?;
        match &req.action {
            Action::Transactions { calls } => {
                for c in calls {
                    self.hit(c.to, "the contract")?;
                    // Addresses inside calldata: every 32-byte word that looks like one.
                    for w in c.data.get(4..).unwrap_or_default().as_chunks::<32>().0 {
                        if w[..12].iter().all(|b| *b == 0) {
                            self.hit(Address::from_slice(&w[12..]), "an address in the calldata")?;
                        }
                    }
                }
            }
            Action::TypedData(td) => {
                let mut set = BTreeSet::new();
                addresses_in(&td.raw, &mut set);
                for a in set {
                    self.hit(a, "an address in the typed data")?;
                }
            }
            Action::PersonalSign { .. } | Action::Informational { .. } => {}
        }
        Ok(())
    }

    /// After simulation: anyone who gains value or approvals.
    pub fn check_simulation(&self, sim: &SimulationResult) -> Verdict {
        for (who, _, _) in sim.gainers() {
            self.hit(who, "a recipient")?;
        }
        for a in &sim.approvals {
            self.hit(a.spender, "a spender")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::request::Call,
        alloy::primitives::{U256, address},
    };

    #[test]
    fn finds_addresses_in_calldata_words() {
        let bad = address!("5555555555555555555555555555555555555555");
        let list = Blocklist::new([bad]);
        let mut data = vec![0xa9, 0x05, 0x9c, 0xbb];
        data.extend_from_slice(bad.into_word().as_slice());
        data.extend_from_slice(&U256::from(1).to_be_bytes::<32>());
        let req = Request {
            chain_id: 1,
            method: "eth_sendTransaction".into(),
            account: address!("1111111111111111111111111111111111111111"),
            action: Action::Transactions {
                calls: vec![Call {
                    to: address!("2222222222222222222222222222222222222222"),
                    data: data.into(),
                    value: U256::ZERO,
                }],
            },
            now: 0,
        };
        assert_eq!(
            list.check_request(&req).unwrap_err().code,
            codes::BLOCKLISTED
        );
        assert!(Blocklist::default().check_request(&req).is_ok());
    }

    #[test]
    fn parses_env_lists() {
        assert_eq!(
            Blocklist::parse(" 0x5555555555555555555555555555555555555555 ,")
                .unwrap()
                .0
                .len(),
            1
        );
        assert!(Blocklist::parse("nope").is_err());
    }
}
