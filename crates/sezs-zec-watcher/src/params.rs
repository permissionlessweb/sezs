//! Consensus parameters the watcher scans with.
//!
//! Production builds know only mainnet and testnet. Regtest exists only when
//! the crate is built with the `regtest` feature (the ephemeral e2e env), so a
//! production binary cannot be pointed at a local chain by configuration.

use zcash_protocol::consensus::{BlockHeight, Network, NetworkType, NetworkUpgrade, Parameters};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchParams {
    Std(Network),
    #[cfg(feature = "regtest")]
    Regtest(zcash_protocol::local_consensus::LocalNetwork),
}

impl Parameters for WatchParams {
    fn network_type(&self) -> NetworkType {
        match self {
            WatchParams::Std(n) => n.network_type(),
            #[cfg(feature = "regtest")]
            WatchParams::Regtest(n) => n.network_type(),
        }
    }

    fn activation_height(&self, nu: NetworkUpgrade) -> Option<BlockHeight> {
        match self {
            WatchParams::Std(n) => n.activation_height(nu),
            #[cfg(feature = "regtest")]
            WatchParams::Regtest(n) => n.activation_height(nu),
        }
    }
}

/// The regtest upgrade schedule used by the e2e env's zakurad: every upgrade
/// through NU6 active at height 1, later ones off. `SEZS_ZEC_REGTEST_NU6_1`,
/// `..._NU6_2`, `..._NU6_3` turn later upgrades on at a height; the node's
/// `[network.testnet_parameters.activation_heights]` must match.
#[cfg(feature = "regtest")]
pub fn regtest() -> zcash_protocol::local_consensus::LocalNetwork {
    let one = Some(BlockHeight::from_u32(1));
    let at = |k: &str| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .map(BlockHeight::from_u32)
    };
    zcash_protocol::local_consensus::LocalNetwork {
        overwinter: one,
        sapling: one,
        blossom: one,
        heartwood: one,
        canopy: one,
        nu5: one,
        nu6: one,
        nu6_1: at("SEZS_ZEC_REGTEST_NU6_1"),
        nu6_2: at("SEZS_ZEC_REGTEST_NU6_2"),
        nu6_3: at("SEZS_ZEC_REGTEST_NU6_3"),
        nu7: None,
    }
}
