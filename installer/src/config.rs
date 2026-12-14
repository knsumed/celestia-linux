//! What the user chose in the installer, and whether it is complete.

use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum DiskSetup {
    Unset,
    /// Wipe one whole disk and partition it automatically.
    Erase { disk: String },
    /// Partitions prepared by the user. Root is formatted, EFI is reused.
    Manual { root: String, efi: String, swap: Option<String> },
}

#[derive(Clone, Debug)]
pub struct Config {
    pub keymap: String,
    /// System language, as a locale such as fr_FR.UTF-8.
    pub locale: String,
    pub timezone: String,
    pub disk: DiskSetup,
    pub encrypt: bool,
    pub luks_pass: String,
    /// Size of the swap partition in GB for automatic partitioning.
    /// 0 means compressed in-memory swap (zram) only.
    pub swap_gb: u32,
    pub hostname: String,
    pub username: String,
    pub fullname: String,
    pub password: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            keymap: "us".into(),
            locale: "en_US.UTF-8".into(),
            timezone: "UTC".into(),
            disk: DiskSetup::Unset,
            encrypt: false,
            luks_pass: String::new(),
            swap_gb: 0,
            hostname: "celestia".into(),
            username: String::new(),
            fullname: String::new(),
            password: String::new(),
        }
    }
}

/// A hostname label: letters, digits and hyphens, 1 to 63 characters,
/// not starting or ending with a hyphen.
pub fn valid_hostname(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A Linux login name: lowercase letter or underscore first, then
/// lowercase letters, digits, underscores or hyphens, 32 characters at most.
pub fn valid_username(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c == '_' => {}
        _ => return false,
    }
    s.len() <= 32
        && s != "root"
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

impl Config {
    /// Everything that still prevents the installation from starting.
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        if self.disk == DiskSetup::Unset {
            p.push("Disk configuration: no disk chosen.".into());
        }
        if self.encrypt {
            if matches!(self.disk, DiskSetup::Manual { .. }) {
                p.push("Disk encryption: not available with manual partitioning.".into());
            } else if self.luks_pass.is_empty() {
                p.push("Disk encryption: no passphrase set.".into());
            }
        }
        if !valid_hostname(&self.hostname) {
            p.push("Hostname: not a valid name.".into());
        }
        if !valid_username(&self.username) {
            p.push("User account: no user created.".into());
        } else if self.password.is_empty() {
            p.push("User account: no password set.".into());
        }
        p
    }

    /// Swap partition size actually used. An encrypted disk gets zram only,
    /// so no unencrypted swap ever sits next to an encrypted root.
    pub fn effective_swap_gb(&self) -> u32 {
        if self.encrypt {
            0
        } else {
            self.swap_gb
        }
    }

    /// Contents of /etc/celestia/system.json. Never contains a password.
    pub fn system_json(&self) -> Value {
        json!({
            "hostname": self.hostname,
            "timezone": self.timezone,
            "keymap": self.keymap,
            "locale": self.locale,
            "user": { "name": self.username, "description": self.fullname },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete() -> Config {
        Config {
            disk: DiskSetup::Erase { disk: "/dev/sda".into() },
            username: "luna".into(),
            password: "pw".into(),
            ..Config::default()
        }
    }

    #[test]
    fn default_config_is_not_installable() {
        let p = Config::default().problems();
        assert!(p.iter().any(|l| l.starts_with("Disk configuration")));
        assert!(p.iter().any(|l| l.starts_with("User account")));
    }

    #[test]
    fn complete_config_has_no_problems() {
        assert!(complete().problems().is_empty());
    }

    #[test]
    fn encryption_needs_a_passphrase_and_an_erased_disk() {
        let mut c = complete();
        c.encrypt = true;
        assert_eq!(c.problems(), vec!["Disk encryption: no passphrase set."]);
        c.luks_pass = "secret".into();
        assert!(c.problems().is_empty());
        c.disk = DiskSetup::Manual { root: "/dev/sda2".into(), efi: "/dev/sda1".into(), swap: None };
        assert_eq!(c.problems(), vec!["Disk encryption: not available with manual partitioning."]);
    }

    #[test]
    fn encrypted_disk_never_gets_a_swap_partition() {
        let mut c = complete();
        c.swap_gb = 8;
        assert_eq!(c.effective_swap_gb(), 8);
        c.encrypt = true;
        assert_eq!(c.effective_swap_gb(), 0);
    }

    #[test]
    fn names_are_validated() {
        assert!(valid_hostname("celestia-pc"));
        assert!(!valid_hostname("-bad"));
        assert!(!valid_hostname("has space"));
        assert!(!valid_hostname(""));
        assert!(valid_username("luna_1"));
        assert!(!valid_username("Luna"));
        assert!(!valid_username("1luna"));
        assert!(!valid_username("root"));
        assert!(!valid_username(""));
    }

    #[test]
    fn system_json_has_no_password() {
        let mut c = complete();
        c.password = "hunter2-secret".into();
        c.luks_pass = "disk-secret".into();
        let s = c.system_json().to_string();
        assert!(!s.contains("hunter2-secret") && !s.contains("disk-secret"));
        assert_eq!(c.system_json()["user"]["name"], "luna");
        assert_eq!(c.system_json()["locale"], "en_US.UTF-8");
    }
}
