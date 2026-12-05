//! Watcher configuration from the environment. Key material is read from
//! files that must not be readable by group or others; it is never printed.

use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub const DEFAULT_UFVK_FILE: &str = "/etc/sezs/zec-ufvk";
pub const DEFAULT_WALLET_DIR: &str = "/var/lib/sezs-zec-watcher";
pub const DEFAULT_SERVER: &str = "http://127.0.0.1:3058";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Main,
    Test,
    /// Local regtest chain (e2e env only; needs the `regtest` build feature).
    #[cfg(feature = "regtest")]
    Regtest,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub network: Net,
    pub ufvk_file: PathBuf,
    pub wallet_dir: PathBuf,
    pub lightwalletd: String,
    pub server: String,
    pub token_file: PathBuf,
    pub min_conf: u32,
    pub poll_secs: u64,
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(|v| v.trim().to_string())
        .unwrap_or_else(|| default.to_string())
}

/// Refuse a secret file that group or others can read.
pub fn check_private_file(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(path)
            .with_context(|| format!("{} is missing or unreadable", path.display()))?;
        ensure!(meta.is_file(), "{} is not a file", path.display());
        let mode = meta.permissions().mode();
        ensure!(
            mode & 0o077 == 0,
            "{} must be mode 0600 or 0400 (group/others can read it now)",
            path.display()
        );
    }
    Ok(())
}

/// Refuse a state directory that group or others can enter.
pub fn check_private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(path)
            .with_context(|| format!("{} is missing", path.display()))?;
        ensure!(meta.is_dir(), "{} is not a directory", path.display());
        ensure!(
            meta.permissions().mode() & 0o077 == 0,
            "{} must be mode 0700 (the wallet database holds the viewing key)",
            path.display()
        );
    }
    Ok(())
}

/// Read a private file's contents (trimmed). The buffer is zeroed on drop.
pub fn read_private(path: &Path) -> Result<Zeroizing<String>> {
    check_private_file(path)?;
    let raw = Zeroizing::new(
        std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?,
    );
    Ok(Zeroizing::new(raw.trim().to_string()))
}

/// The server URL must be loopback: the watcher channel is not public.
pub fn check_loopback(url: &str) -> Result<()> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| anyhow::anyhow!("SEZS_SERVER_URL must be http://127.0.0.1:<port>"))?;
    let host = rest.split(['/', ':']).next().unwrap_or("");
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        bail!("SEZS_SERVER_URL must point at loopback, not {host}");
    }
    Ok(())
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let network = match env_or("SEZS_ZEC_NETWORK", "main").as_str() {
            "main" | "mainnet" => Net::Main,
            "test" | "testnet" => Net::Test,
            #[cfg(feature = "regtest")]
            "regtest" => Net::Regtest,
            #[cfg(not(feature = "regtest"))]
            "regtest" => bail!("this sezs-zec-watcher build has no regtest support (build with --features regtest for the e2e env)"),
            other => bail!("SEZS_ZEC_NETWORK must be main or test, not {other}"),
        };
        let lightwalletd = env_or("SEZS_ZEC_LIGHTWALLETD", "");
        ensure!(
            !lightwalletd.is_empty(),
            "SEZS_ZEC_LIGHTWALLETD is required (e.g. https://<host>:443 or http://127.0.0.1:9067)"
        );
        #[cfg(feature = "regtest")]
        if network == Net::Regtest {
            // A regtest chain only ever runs on this machine.
            check_loopback(&lightwalletd)
                .map_err(|_| anyhow::anyhow!("regtest lightwalletd must be http://127.0.0.1:<port>"))?;
        }
        let server = env_or("SEZS_SERVER_URL", DEFAULT_SERVER);
        check_loopback(&server)?;
        let min_conf: u32 = env_or("SEZS_ZEC_MIN_CONF", "3")
            .parse()
            .context("SEZS_ZEC_MIN_CONF must be a number")?;
        ensure!(min_conf >= 1, "SEZS_ZEC_MIN_CONF must be at least 1");
        Ok(Self {
            network,
            ufvk_file: env_or("SEZS_ZEC_UFVK_FILE", DEFAULT_UFVK_FILE).into(),
            wallet_dir: env_or("SEZS_ZEC_WALLET_DIR", DEFAULT_WALLET_DIR).into(),
            lightwalletd,
            server,
            token_file: env_or("SEZS_WATCHER_TOKEN_FILE", "/etc/sezs/watcher-token").into(),
            min_conf,
            poll_secs: env_or("SEZS_WATCHER_POLL_SECS", "30")
                .parse()
                .context("SEZS_WATCHER_POLL_SECS must be a number")?,
        })
    }

    pub fn wallet_db(&self) -> PathBuf {
        self.wallet_dir.join("wallet.sqlite")
    }

    pub fn reported_file(&self) -> PathBuf {
        self.wallet_dir.join("reported.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_must_be_loopback() {
        assert!(check_loopback("http://127.0.0.1:3058").is_ok());
        assert!(check_loopback("http://localhost:3058").is_ok());
        assert!(check_loopback("https://permissionless.money/alpha/sezs/api").is_err());
        assert!(check_loopback("http://10.0.0.5:3058").is_err());
        assert!(check_loopback("http://127.0.0.1.evil.example:3058").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn private_files_and_dirs() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::TempDir::new().unwrap();
        let f = d.path().join("k");
        std::fs::write(&f, " uview1abc \n").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_private(&f).is_err());
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(read_private(&f).unwrap().as_str(), "uview1abc");
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(check_private_dir(d.path()).is_err());
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(check_private_dir(d.path()).is_ok());
    }
}
