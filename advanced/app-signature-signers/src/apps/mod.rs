//! App policies. Each app lives in its own module, `src/apps/<id>/`, and is registered with one
//! line in the list below. See CONTRIBUTING-APP.md.
//!
//! Every app module exposes `pub fn policy() -> anyhow::Result<Arc<dyn AppPolicy>>`, which reads
//! the app's own `<ID>_*` environment variables, if any.

use {crate::policy::AppPolicy, std::sync::Arc};

macro_rules! apps {
    ($($id:ident),* $(,)?) => {
        $(pub mod $id;)*

        /// Every registered app id.
        pub const IDS: &[&str] = &[$(stringify!($id)),*];

        /// The policy for `APP=<id>`.
        pub fn build(id: &str) -> anyhow::Result<Arc<dyn AppPolicy>> {
            match id {
                $(stringify!($id) => $id::policy(),)*
                other => anyhow::bail!("unknown APP={other}; registered: {IDS:?}"),
            }
        }
    };
}

// One line per app, in alphabetical order.
apps! {
    aave,
    across,
    blur,
    compound,
    cow,
    curve,
    eigenlayer,
    etherfi,
    lido,
    morpho,
    oneinch,
    opensea,
    pendle,
    rocketpool,
    safe,
    sky,
    spark,
    stargate,
    uniswap,
}
