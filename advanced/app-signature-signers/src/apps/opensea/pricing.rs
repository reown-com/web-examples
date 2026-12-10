//! Is an NFT trade priced fairly? The best-effort rule shared by the NFT marketplace policies
//! (OpenSea here, Blur in `src/apps/blur/`).
//!
//! The classic NFT drain is a valid marketplace order that sells the victim's NFTs for nothing:
//! a listing at ~0, a "listing" whose payment goes to someone else, or a bid acceptance for dust.
//! The policies check who is paid structurally (the seller is paid, fees go only to the
//! marketplace and the creator within caps). This module checks *how much*:
//!
//! 1. **Never for nothing.** A sale must pay the seller something, and at least
//!    [`PriceRules::min_price`] when it's priced in the chain's base currency (ETH or wrapped
//!    ETH; see `Deployment::base_currencies`).
//! 2. **Not far below the floor.** If the collection is in the floor feed, a sale's gross price
//!    must be at least `floor × units × (1 − max_below_floor_bps)`. Default: refuse anything more
//!    than 50% below the floor.
//! 3. **Not far above the floor.** If the collection is in the feed, a purchase or bid may cost
//!    at most `floor × units × (1 + max_above_floor_bps)`. Default: refuse anything more than
//!    double the floor. This catches "fake bid" lures (bid a fortune on a worthless NFT the
//!    attacker owns) and wash-trade drains.
//! 4. **Creator fees** are exact when the feed lists the collection's creator fee recipients;
//!    otherwise any non-marketplace fee recipient is capped in total (`creator_max_bps`).
//!
//! Floors come from an optional JSON file (`<APP>_COLLECTIONS`), which a deployment refreshes
//! from its own price source (OpenSea's collection stats API, Blur's, Reservoir, ...):
//!
//! ```json
//! [{ "chainId": 1, "collection": "0xbc4c…", "floor": "9500000000000000000",
//!    "creatorFees": [{ "recipient": "0xa858…", "bps": 250 }] }]
//! ```
//!
//! `floor` is per unit, in the chain's base currency (wei). With `<APP>_REQUIRE_FLOOR=true`, a
//! collection missing from the feed, or a trade in a currency the feed can't value (USDC, ...),
//! is refused instead of signed on the structural checks alone.

use {
    crate::policy::{Rejection, Verdict},
    alloy::primitives::{Address, U256},
    serde::Deserialize,
    std::{
        collections::{BTreeMap, BTreeSet},
        str::FromStr,
    },
};

/// Basis points in one.
pub const BPS: u32 = 10_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorFee {
    pub recipient: Address,
    pub bps: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub chain_id: u64,
    pub collection: Address,
    /// Floor per unit, in the chain's base currency.
    #[serde(deserialize_with = "de_u256")]
    pub floor: U256,
    /// The creator fees the marketplace enforces for the collection, if known.
    #[serde(default)]
    pub creator_fees: Option<Vec<CreatorFee>>,
}

fn de_u256<'de, D: serde::Deserializer<'de>>(d: D) -> Result<U256, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    crate::request::parse_u256(&v).map_err(|_| serde::de::Error::custom("not a number"))
}

/// Collections the deployment knows a floor (and creator fees) for.
#[derive(Debug, Clone, Default)]
pub struct FloorFeed(BTreeMap<(u64, Address), Collection>);

impl FloorFeed {
    pub fn new(entries: impl IntoIterator<Item = Collection>) -> Self {
        Self(
            entries
                .into_iter()
                .map(|c| ((c.chain_id, c.collection), c))
                .collect(),
        )
    }

    pub fn parse(json: &str) -> anyhow::Result<Self> {
        Ok(Self::new(serde_json::from_str::<Vec<Collection>>(json)?))
    }

    pub fn get(&self, chain_id: u64, collection: Address) -> Option<&Collection> {
        self.0.get(&(chain_id, collection))
    }
}

/// Stable rejection codes, per app (`<app>_price_below_floor`, ...).
#[derive(Debug, Clone, Copy)]
pub struct PriceCodes {
    pub below_floor: &'static str,
    pub above_floor: &'static str,
    pub unpriced: &'static str,
    pub fees: &'static str,
}

#[derive(Debug, Clone)]
pub struct PriceRules {
    pub codes: PriceCodes,
    pub feed: FloorFeed,
    /// Least a sale in the base currency may gross, in wei.
    pub min_price: U256,
    pub max_below_floor_bps: u32,
    pub max_above_floor_bps: u32,
    pub require_floor: bool,
    /// The marketplace's own fee recipients and the largest share they may take.
    pub marketplace_fee_recipients: BTreeSet<Address>,
    pub marketplace_max_bps: u32,
    /// The largest share all other fee recipients together may take, when the feed doesn't list
    /// the collection's creator fees.
    pub creator_max_bps: u32,
}

/// Defaults: 0.00001 ETH minimum, 50% below / 100% above the floor, 2.5% marketplace fee, 10%
/// creator fees.
pub const DEFAULT_MIN_PRICE: u64 = 10_000_000_000_000;
pub const DEFAULT_MAX_BELOW_FLOOR_BPS: u32 = 5_000;
pub const DEFAULT_MAX_ABOVE_FLOOR_BPS: u32 = 10_000;
pub const DEFAULT_CREATOR_MAX_BPS: u32 = 1_000;

impl PriceRules {
    /// Reads `<PREFIX>_COLLECTIONS` (a file path), `<PREFIX>_MIN_PRICE_WEI`,
    /// `<PREFIX>_MAX_BELOW_FLOOR_BPS`, `<PREFIX>_MAX_ABOVE_FLOOR_BPS`, `<PREFIX>_REQUIRE_FLOOR`,
    /// `<PREFIX>_MAX_CREATOR_FEE_BPS`.
    pub fn from_env(
        prefix: &str,
        codes: PriceCodes,
        marketplace_fee_recipients: BTreeSet<Address>,
        marketplace_max_bps: u32,
    ) -> anyhow::Result<Self> {
        let var = |k: &str| std::env::var(format!("{prefix}_{k}")).ok().filter(|v| !v.is_empty());
        let feed = match var("COLLECTIONS") {
            Some(path) => FloorFeed::parse(&std::fs::read_to_string(&path).map_err(|e| {
                anyhow::anyhow!("{prefix}_COLLECTIONS {path}: {e}")
            })?)?,
            None => FloorFeed::default(),
        };
        let bps = |k: &str, default: u32| -> anyhow::Result<u32> {
            Ok(var(k).map(|v| v.parse()).transpose()?.unwrap_or(default))
        };
        let rules = Self {
            codes,
            feed,
            min_price: var("MIN_PRICE_WEI")
                .map(|v| U256::from_str(&v))
                .transpose()?
                .unwrap_or(U256::from(DEFAULT_MIN_PRICE)),
            max_below_floor_bps: bps("MAX_BELOW_FLOOR_BPS", DEFAULT_MAX_BELOW_FLOOR_BPS)?,
            max_above_floor_bps: bps("MAX_ABOVE_FLOOR_BPS", DEFAULT_MAX_ABOVE_FLOOR_BPS)?,
            require_floor: var("REQUIRE_FLOOR").is_some_and(|v| v == "true" || v == "1"),
            marketplace_fee_recipients,
            marketplace_max_bps,
            creator_max_bps: bps("MAX_CREATOR_FEE_BPS", DEFAULT_CREATOR_MAX_BPS)?,
        };
        anyhow::ensure!(rules.max_below_floor_bps <= BPS, "{prefix}_MAX_BELOW_FLOOR_BPS above 100%");
        anyhow::ensure!(rules.creator_max_bps <= 2_500, "{prefix}_MAX_CREATOR_FEE_BPS above 25% is refused");
        Ok(rules)
    }

    fn reject(code: &'static str, msg: impl Into<String>) -> Rejection {
        Rejection::new(code, msg)
    }

    /// The floor value of `lots` (collection, units), if every collection is in the feed.
    fn floor_of(&self, chain_id: u64, lots: &[(Address, U256)]) -> Option<U256> {
        lots.iter().try_fold(U256::ZERO, |acc, (c, units)| {
            self.feed
                .get(chain_id, *c)
                .map(|f| acc.saturating_add(f.floor.saturating_mul(*units)))
        })
    }

    /// The user sells `lots` for `gross` (before fees) in a currency that is (`in_base`) or isn't
    /// the chain's base currency.
    pub fn check_sale(&self, chain_id: u64, lots: &[(Address, U256)], in_base: bool, gross: U256) -> Verdict {
        if gross.is_zero() {
            return Err(Self::reject(self.codes.below_floor, "the NFTs would be sold for nothing"));
        }
        if !in_base {
            return self.unpriced("a sale in a currency the floor feed can't value");
        }
        if gross < self.min_price {
            return Err(Self::reject(
                self.codes.below_floor,
                format!("a sale for {gross} wei is below the {} wei minimum", self.min_price),
            ));
        }
        match self.floor_of(chain_id, lots) {
            Some(floor) => {
                let least = floor * U256::from(BPS - self.max_below_floor_bps) / U256::from(BPS);
                if gross < least {
                    return Err(Self::reject(
                        self.codes.below_floor,
                        format!(
                            "a sale for {gross} wei is more than {} bps below the {floor} wei floor",
                            self.max_below_floor_bps
                        ),
                    ));
                }
                Ok(())
            }
            None => self.unpriced("a collection without a known floor"),
        }
    }

    /// The user buys (or bids on) `lots` for at most `cost`.
    pub fn check_purchase(&self, chain_id: u64, lots: &[(Address, U256)], in_base: bool, cost: U256) -> Verdict {
        if !in_base {
            return self.unpriced("a purchase in a currency the floor feed can't value");
        }
        match self.floor_of(chain_id, lots) {
            Some(floor) => {
                let most = floor * U256::from(BPS + self.max_above_floor_bps) / U256::from(BPS);
                if cost > most {
                    return Err(Self::reject(
                        self.codes.above_floor,
                        format!(
                            "paying {cost} wei is more than {} bps above the {floor} wei floor",
                            self.max_above_floor_bps
                        ),
                    ));
                }
                Ok(())
            }
            None => self.unpriced("a collection without a known floor"),
        }
    }

    fn unpriced(&self, what: &str) -> Verdict {
        if self.require_floor {
            Err(Self::reject(self.codes.unpriced, format!("{what} isn't signed")))
        } else {
            Ok(())
        }
    }

    /// Fees taken out of a sale of `collections` grossing `gross`: `fees` lists (recipient,
    /// amount). The marketplace's recipients may take `marketplace_max_bps` together; everyone
    /// else is a creator fee: exactly the feed's recipients within their bps when the feed lists
    /// them, otherwise `creator_max_bps` in total.
    pub fn check_fees(
        &self,
        chain_id: u64,
        collections: &BTreeSet<Address>,
        gross: U256,
        fees: &[(Address, U256)],
    ) -> Verdict {
        let within = |amount: U256, bps: u32| amount * U256::from(BPS) <= gross * U256::from(bps) + U256::from(BPS);
        let mut marketplace = U256::ZERO;
        let mut creators: BTreeMap<Address, U256> = BTreeMap::new();
        for (r, a) in fees {
            if self.marketplace_fee_recipients.contains(r) {
                marketplace += *a;
            } else {
                *creators.entry(*r).or_default() += *a;
            }
        }
        if !within(marketplace, self.marketplace_max_bps) {
            return Err(Self::reject(
                self.codes.fees,
                format!("the marketplace fee {marketplace} of {gross} is above {} bps", self.marketplace_max_bps),
            ));
        }
        // Creator fee recipients the feed knows for every collection in the trade.
        let known: Option<BTreeMap<Address, u32>> = collections.iter().try_fold(BTreeMap::new(), |mut m, c| {
            let fees = self.feed.get(chain_id, *c)?.creator_fees.as_ref()?;
            for f in fees {
                let e = m.entry(f.recipient).or_insert(0);
                *e = (*e).max(f.bps);
            }
            Some(m)
        });
        match known {
            Some(known) => {
                for (r, a) in &creators {
                    match known.get(r) {
                        Some(bps) if within(*a, *bps) => {}
                        Some(bps) => {
                            return Err(Self::reject(
                                self.codes.fees,
                                format!("creator fee {a} to {r} is above the collection's {bps} bps"),
                            ));
                        }
                        None => {
                            return Err(Self::reject(
                                self.codes.fees,
                                format!("{r} is paid {a} out of your sale, and isn't the collection's creator"),
                            ));
                        }
                    }
                }
            }
            None => {
                let total = creators.values().fold(U256::ZERO, |a, b| a + *b);
                if !within(total, self.creator_max_bps) {
                    return Err(Self::reject(
                        self.codes.fees,
                        format!(
                            "{total} of {gross} goes to others than you and the marketplace, above {} bps",
                            self.creator_max_bps
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use {super::*, alloy::primitives::address};

    const NFT: Address = address!("bc4ca0eda7647a8ab7c2061c2e118a18a936f13d");
    const MARKET: Address = address!("0000a26b00c1F0DF003000390027140000fAa719");
    const CREATOR: Address = address!("a858ddc0445d8131dac4d1de01f834ffcba52ef1");
    const EVIL: Address = address!("5555555555555555555555555555555555555555");
    const CODES: PriceCodes = PriceCodes { below_floor: "below", above_floor: "above", unpriced: "unpriced", fees: "fees" };

    fn rules(feed: FloorFeed) -> PriceRules {
        PriceRules {
            codes: CODES,
            feed,
            min_price: U256::from(DEFAULT_MIN_PRICE),
            max_below_floor_bps: DEFAULT_MAX_BELOW_FLOOR_BPS,
            max_above_floor_bps: DEFAULT_MAX_ABOVE_FLOOR_BPS,
            require_floor: false,
            marketplace_fee_recipients: [MARKET].into(),
            marketplace_max_bps: 250,
            creator_max_bps: DEFAULT_CREATOR_MAX_BPS,
        }
    }

    fn eth(milli: u64) -> U256 {
        U256::from(milli) * U256::from(10u64.pow(15))
    }

    fn feed() -> FloorFeed {
        FloorFeed::parse(&format!(
            r#"[{{"chainId":1,"collection":"{NFT}","floor":"10000000000000000000","creatorFees":[{{"recipient":"{CREATOR}","bps":250}}]}}]"#
        ))
        .unwrap()
    }

    #[test]
    fn sales_need_a_price_and_respect_the_floor() {
        let r = rules(feed());
        let lots = [(NFT, U256::from(1))];
        assert_eq!(r.check_sale(1, &lots, true, U256::ZERO).unwrap_err().code, "below");
        assert_eq!(r.check_sale(1, &lots, true, U256::from(1)).unwrap_err().code, "below");
        assert!(r.check_sale(1, &lots, true, eth(9_000)).is_ok());
        assert!(r.check_sale(1, &lots, true, eth(5_000)).is_ok());
        assert_eq!(r.check_sale(1, &lots, true, eth(4_999)).unwrap_err().code, "below");
        // Two units: twice the floor.
        assert_eq!(r.check_sale(1, &[(NFT, U256::from(2))], true, eth(9_000)).unwrap_err().code, "below");
    }

    #[test]
    fn purchases_respect_the_floor() {
        let r = rules(feed());
        let lots = [(NFT, U256::from(1))];
        assert!(r.check_purchase(1, &lots, true, eth(20_000)).is_ok());
        assert_eq!(r.check_purchase(1, &lots, true, eth(20_001)).unwrap_err().code, "above");
    }

    #[test]
    fn unknown_collections_pass_unless_floors_are_required() {
        let mut r = rules(FloorFeed::default());
        let lots = [(NFT, U256::from(1))];
        assert!(r.check_sale(1, &lots, true, eth(1)).is_ok());
        assert!(r.check_sale(1, &lots, false, U256::from(1)).is_ok());
        r.require_floor = true;
        assert_eq!(r.check_sale(1, &lots, true, eth(1)).unwrap_err().code, "unpriced");
        assert_eq!(r.check_purchase(1, &lots, false, eth(1)).unwrap_err().code, "unpriced");
    }

    #[test]
    fn fees_are_capped_and_creators_exact_when_known() {
        let set: BTreeSet<Address> = [NFT].into();
        let gross = eth(10_000);
        let generic = rules(FloorFeed::default());
        assert!(generic.check_fees(1, &set, gross, &[(MARKET, eth(250)), (EVIL, eth(1_000))]).is_ok());
        assert_eq!(generic.check_fees(1, &set, gross, &[(MARKET, eth(251))]).unwrap_err().code, "fees");
        assert_eq!(generic.check_fees(1, &set, gross, &[(EVIL, eth(1_001))]).unwrap_err().code, "fees");
        let known = rules(feed());
        assert!(known.check_fees(1, &set, gross, &[(MARKET, eth(100)), (CREATOR, eth(250))]).is_ok());
        assert_eq!(known.check_fees(1, &set, gross, &[(EVIL, eth(1))]).unwrap_err().code, "fees");
        assert_eq!(known.check_fees(1, &set, gross, &[(CREATOR, eth(300))]).unwrap_err().code, "fees");
    }
}
