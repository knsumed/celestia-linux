//! What each `flake` command does. Programs are run through `Runner`,
//! so every rule here is tested without Nix.

use serde_json::{json, Value};
use std::path::PathBuf;

pub struct Out {
    pub ok: bool,
    pub stdout: String,
}

pub trait Runner {
    /// Run a program. With `capture`, its output is returned instead of
    /// being shown to the user.
    fn run(&mut self, argv: &[&str], capture: bool) -> Out;
}

pub struct Ctx<'a> {
    /// /etc/celestia
    pub dir: PathBuf,
    /// /etc/celestia-state: the package list and lock file of the
    /// running generation, written by the system itself.
    pub state_dir: PathBuf,
    pub runner: &'a mut dyn Runner,
    pub echo: bool,
    pub said: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct State {
    pub packages: Vec<String>,
    pub unfree: bool,
}

type Res = Result<(), String>;

pub const SYSTEM_PROFILE: &str = "/nix/var/nix/profiles/system";

/// A nixpkgs attribute name such as `vlc` or `kdePackages.kate`.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['.', '-'])
        && !s.ends_with('.')
        && !s.contains("..")
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
}

impl Ctx<'_> {
    fn say(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if self.echo {
            println!("{msg}");
        }
        self.said.push(msg);
    }

    fn dir_str(&self) -> String {
        self.dir.to_string_lossy().into_owned()
    }

    fn list_path(&self) -> PathBuf {
        self.dir.join("packages.json")
    }

    pub fn load(&self) -> Result<State, String> {
        let path = self.list_path();
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("Cannot read {}: {e}\nIs this a Celestia Linux system?", path.display()))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{} is damaged: {e}", path.display()))?;
        let packages = v["packages"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        Ok(State { packages, unfree: v["unfree"].as_bool().unwrap_or(false) })
    }

    fn save(&self, st: &State) -> Res {
        let mut packages = st.packages.clone();
        packages.sort();
        packages.dedup();
        let text = serde_json::to_string_pretty(&json!({ "packages": packages, "unfree": st.unfree })).unwrap() + "\n";
        // Write next to the file, then rename: the list is never half-written.
        let tmp = self.dir.join("packages.json.tmp");
        std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, self.list_path())).map_err(|e| format!("Cannot write the package list: {e}"))
    }

    fn rebuild(&mut self) -> bool {
        self.say("Rebuilding the system…");
        let target = format!("{}#celestia", self.dir_str());
        self.runner.run(&["nixos-rebuild", "switch", "--flake", &target], false).ok
    }

    /// Save `new`, rebuild, and put `old` back if the rebuild fails.
    fn apply(&mut self, old: &State, new: &State) -> Res {
        self.save(new)?;
        if self.rebuild() {
            Ok(())
        } else {
            self.save(old)?;
            Err("The system could not be rebuilt. Nothing was changed.".into())
        }
    }

    /// Some(unfree) when the package exists in the locked nixpkgs.
    fn lookup(&mut self, name: &str) -> Option<bool> {
        let dir = self.dir_str();
        let attr = format!("nixpkgs#{name}.meta.unfree");
        let out = self.runner.run(&["nix", "eval", "--inputs-from", &dir, "--json", &attr], true);
        if out.ok {
            return Some(out.stdout.trim() == "true");
        }
        let attr = format!("nixpkgs#{name}.name");
        self.runner.run(&["nix", "eval", "--inputs-from", &dir, "--raw", &attr], true).ok.then_some(false)
    }

    /// (name, version, description) of the packages matching `term`.
    fn find(&mut self, term: &str) -> Vec<(String, String, String)> {
        let dir = self.dir_str();
        let out = self.runner.run(&["nix", "search", "--inputs-from", &dir, "nixpkgs", term, "--json"], true);
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&out.stdout) else {
            return Vec::new();
        };
        let mut v: Vec<_> = map
            .iter()
            .map(|(k, p)| {
                // "legacyPackages.x86_64-linux.kdePackages.kate" -> "kdePackages.kate"
                let name = k.splitn(3, '.').nth(2).unwrap_or(k).to_string();
                (name, p["version"].as_str().unwrap_or("").to_string(), p["description"].as_str().unwrap_or("").to_string())
            })
            .collect();
        // Exact and shortest names first.
        v.sort_by_key(|(n, _, _)| (n != term, !n.starts_with(term), n.len(), n.clone()));
        v
    }

    pub fn install(&mut self, names: &[String]) -> Res {
        if names.is_empty() {
            return Err("Which package? Example: sudo flake install vlc".into());
        }
        let old = self.load()?;
        let mut new = old.clone();
        for name in names {
            if !valid_name(name) {
                return Err(format!("\"{name}\" is not a valid package name."));
            }
            if new.packages.contains(name) {
                self.say(format!("{name} is already installed."));
                continue;
            }
            match self.lookup(name) {
                None => {
                    let mut msg = format!("No package named \"{name}\". Nothing was changed.");
                    let near: Vec<String> = self.find(name).into_iter().take(5).map(|(n, _, _)| n).collect();
                    if !near.is_empty() {
                        msg += &format!("\nDid you mean: {}", near.join(", "));
                    }
                    return Err(msg);
                }
                Some(true) if !old.unfree => {
                    return Err(format!(
                        "{name} is unfree software, and unfree packages are turned off. Nothing was changed.\nTo allow them: sudo flake unfree enable"
                    ));
                }
                Some(_) => new.packages.push(name.clone()),
            }
        }
        let added: Vec<String> = new.packages.iter().filter(|p| !old.packages.contains(p)).cloned().collect();
        if added.is_empty() {
            return Ok(());
        }
        self.say(format!("Adding {} to your packages", added.join(", ")));
        self.apply(&old, &new)?;
        self.say(format!("Done. {} installed.", added.join(", ")));
        Ok(())
    }

    pub fn remove(&mut self, names: &[String]) -> Res {
        if names.is_empty() {
            return Err("Which package? Example: sudo flake remove vlc".into());
        }
        let old = self.load()?;
        if let Some(missing) = names.iter().find(|n| !old.packages.contains(n)) {
            return Err(format!(
                "{missing} is not in your package list, so nothing was changed.\nSee your packages with: flake list\n(Apps that come with Celestia are not removed with this command.)"
            ));
        }
        let mut new = old.clone();
        new.packages.retain(|p| !names.contains(p));
        self.say(format!("Removing {} from your packages", names.join(", ")));
        self.apply(&old, &new)?;
        self.say(format!("Done. {} removed.", names.join(", ")));
        Ok(())
    }

    pub fn update(&mut self) -> Res {
        let lock = self.dir.join("flake.lock");
        let before = std::fs::read(&lock).ok();
        let restore = |before: &Option<Vec<u8>>| {
            if let Some(bytes) = before {
                let _ = std::fs::write(&lock, bytes);
            }
        };
        self.say("Looking for updates…");
        let dir = self.dir_str();
        if !self.runner.run(&["nix", "flake", "update", "--flake", &dir], false).ok {
            restore(&before);
            return Err("Could not check for updates. Are you connected to the internet? Nothing was changed.".into());
        }
        if before.is_some() && std::fs::read(&lock).ok() == before {
            self.say("Everything is already up to date.");
            return Ok(());
        }
        if !self.rebuild() {
            restore(&before);
            return Err("The update could not be applied. Your system is unchanged.".into());
        }
        self.say("Done. The system is up to date.");
        Ok(())
    }

    pub fn search(&mut self, term: &str) -> Res {
        if term.is_empty() {
            return Err("Search for what? Example: flake search editor".into());
        }
        let installed = self.load().map(|s| s.packages).unwrap_or_default();
        let found = self.find(term);
        if found.is_empty() {
            self.say(format!("No package matches \"{term}\"."));
            return Ok(());
        }
        for (name, version, desc) in found.iter().take(40) {
            let mark = if installed.contains(name) { " [installed]" } else { "" };
            self.say(format!("{name} {version}{mark}\n    {desc}"));
        }
        if found.len() > 40 {
            self.say(format!("…and {} more. Use a more precise word to narrow the search.", found.len() - 40));
        }
        Ok(())
    }

    pub fn list(&mut self) -> Res {
        let st = self.load()?;
        if st.packages.is_empty() {
            self.say("You have not installed any extra package yet.\nInstall one with: sudo flake install <package>");
        } else {
            for p in &st.packages {
                self.say(p.clone());
            }
        }
        Ok(())
    }

    pub fn rollback(&mut self) -> Res {
        self.say("Going back to the previous system…");
        // What `nixos-rebuild --rollback` does, without its need for a
        // classic (non-flake) configuration: select the previous
        // generation, then start it.
        if !self.runner.run(&["nix-env", "--profile", SYSTEM_PROFILE, "--rollback"], false).ok {
            return Err("There is no previous system to go back to. Your system is unchanged.".into());
        }
        let switch = format!("{SYSTEM_PROFILE}/bin/switch-to-configuration");
        if !self.runner.run(&[&switch, "switch"], false).ok {
            return Err("The previous system is selected but could not be started now.\nRestart the computer to finish going back.".into());
        }
        // The previous system carries its own package list and lock file:
        // bring them back too, so `flake list` matches what is installed.
        for file in ["packages.json", "flake.lock"] {
            let from = self.state_dir.join(file);
            if from.exists() {
                std::fs::copy(&from, self.dir.join(file)).map_err(|e| format!("The system went back, but {file} could not be restored: {e}"))?;
            }
        }
        self.say("Done. You are back on the previous system.");
        Ok(())
    }

    pub fn unfree(&mut self, action: Option<&str>) -> Res {
        let old = self.load()?;
        let want = match action {
            Some("enable") => true,
            Some("disable") => false,
            None | Some("status") => {
                self.say(format!("Unfree packages are {}.", if old.unfree { "allowed" } else { "turned off" }));
                return Ok(());
            }
            Some(other) => return Err(format!("Unknown option \"{other}\". Use: flake unfree enable | disable | status")),
        };
        if old.unfree == want {
            self.say(format!("Unfree packages are already {}.", if want { "allowed" } else { "turned off" }));
            return Ok(());
        }
        let new = State { unfree: want, ..old.clone() };
        if let Err(e) = self.apply(&old, &new) {
            return Err(if want { e } else { format!("{e}\nRemove your unfree packages first, then try again.") });
        }
        self.say(format!("Done. Unfree packages are now {}.", if want { "allowed" } else { "turned off" }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pretends to be Nix: knows three packages, one of them unfree.
    struct Fake {
        calls: Vec<String>,
        rebuild_ok: bool,
        update_ok: bool,
        new_lock: Option<&'static str>,
        dir: PathBuf,
    }

    impl Runner for Fake {
        fn run(&mut self, argv: &[&str], _capture: bool) -> Out {
            let line = argv.join(" ");
            self.calls.push(line.clone());
            let out = |ok: bool, s: &str| Out { ok, stdout: s.into() };
            if line.starts_with("nix eval") {
                let attr = argv.last().unwrap();
                return match *attr {
                    "nixpkgs#vlc.meta.unfree" | "nixpkgs#kdePackages.kate.meta.unfree" => out(true, "false"),
                    "nixpkgs#steam.meta.unfree" => out(true, "true"),
                    _ => out(false, ""),
                };
            }
            if line.starts_with("nix search") {
                return out(
                    true,
                    r#"{"legacyPackages.x86_64-linux.vlc":{"version":"3.0","description":"Media player"},
                        "legacyPackages.x86_64-linux.kdePackages.kate":{"version":"25","description":"Text editor"},
                        "legacyPackages.x86_64-linux.vlc-bittorrent":{"version":"2","description":"Plugin"}}"#,
                );
            }
            if line.starts_with("nix flake update") {
                if let (true, Some(text)) = (self.update_ok, self.new_lock) {
                    std::fs::write(self.dir.join("flake.lock"), text).unwrap();
                }
                return out(self.update_ok, "");
            }
            out(self.rebuild_ok, "")
        }
    }

    struct Box_ {
        dir: PathBuf,
        fake: Fake,
    }

    fn setup(name: &str, list: &str) -> Box_ {
        let dir = std::env::temp_dir().join(format!("celestia-flake-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        std::fs::write(dir.join("packages.json"), list).unwrap();
        std::fs::write(dir.join("flake.lock"), "lock-v1").unwrap();
        Box_ { fake: Fake { calls: vec![], rebuild_ok: true, update_ok: true, new_lock: Some("lock-v2"), dir: dir.clone() }, dir }
    }

    fn ctx(b: &mut Box_) -> Ctx<'_> {
        Ctx { dir: b.dir.clone(), state_dir: b.dir.join("state"), runner: &mut b.fake, echo: false, said: vec![] }
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn list_of(b: &Box_) -> State {
        let mut fake = Fake { calls: vec![], rebuild_ok: true, update_ok: true, new_lock: None, dir: b.dir.clone() };
        Ctx { dir: b.dir.clone(), state_dir: b.dir.join("state"), runner: &mut fake, echo: false, said: vec![] }.load().unwrap()
    }

    const EMPTY: &str = r#"{"packages":[],"unfree":false}"#;

    #[test]
    fn install_adds_the_package_and_rebuilds() {
        let mut b = setup("install", EMPTY);
        ctx(&mut b).install(&names(&["vlc", "kdePackages.kate"])).unwrap();
        assert_eq!(list_of(&b).packages, ["kdePackages.kate", "vlc"]);
        let target = format!("nixos-rebuild switch --flake {}#celestia", b.dir.display());
        assert_eq!(b.fake.calls.iter().filter(|c| **c == target).count(), 1, "one rebuild for both packages");
    }

    #[test]
    fn unknown_package_changes_nothing_and_suggests() {
        let mut b = setup("unknown", EMPTY);
        let err = ctx(&mut b).install(&names(&["vlc", "vlcc"])).unwrap_err();
        assert!(err.contains("No package named \"vlcc\". Nothing was changed."));
        assert!(err.contains("Did you mean: vlc"));
        assert!(list_of(&b).packages.is_empty(), "vlc must not be added either");
        assert!(!b.fake.calls.iter().any(|c| c.starts_with("nixos-rebuild")));
    }

    #[test]
    fn failed_rebuild_restores_the_list() {
        let mut b = setup("failed", r#"{"packages":["vlc"],"unfree":false}"#);
        b.fake.rebuild_ok = false;
        let err = ctx(&mut b).install(&names(&["kdePackages.kate"])).unwrap_err();
        assert_eq!(err, "The system could not be rebuilt. Nothing was changed.");
        assert_eq!(list_of(&b).packages, ["vlc"]);
    }

    #[test]
    fn unfree_package_is_refused_until_enabled() {
        let mut b = setup("unfree", EMPTY);
        let err = ctx(&mut b).install(&names(&["steam"])).unwrap_err();
        assert!(err.contains("sudo flake unfree enable"));
        assert!(list_of(&b).packages.is_empty());
        ctx(&mut b).unfree(Some("enable")).unwrap();
        assert!(list_of(&b).unfree);
        ctx(&mut b).install(&names(&["steam"])).unwrap();
        assert_eq!(list_of(&b).packages, ["steam"]);
    }

    #[test]
    fn installing_twice_does_not_rebuild() {
        let mut b = setup("twice", r#"{"packages":["vlc"],"unfree":false}"#);
        let mut c = ctx(&mut b);
        c.install(&names(&["vlc"])).unwrap();
        assert_eq!(c.said, ["vlc is already installed."]);
        assert!(b.fake.calls.is_empty());
    }

    #[test]
    fn strange_names_never_reach_nix() {
        let mut b = setup("names", EMPTY);
        for bad in ["vlc; rm -rf /", "--help", "a b", "", "..", "x#y"] {
            assert!(ctx(&mut b).install(&names(&[bad])).is_err(), "{bad:?}");
        }
        assert!(b.fake.calls.is_empty());
        assert!(valid_name("kdePackages.kate") && valid_name("gtk+3") && valid_name("python3_12"));
    }

    #[test]
    fn remove_takes_the_package_out() {
        let mut b = setup("remove", r#"{"packages":["kdePackages.kate","vlc"],"unfree":false}"#);
        ctx(&mut b).remove(&names(&["vlc"])).unwrap();
        assert_eq!(list_of(&b).packages, ["kdePackages.kate"]);
    }

    #[test]
    fn removing_something_not_installed_changes_nothing() {
        let mut b = setup("remove-missing", r#"{"packages":["vlc"],"unfree":false}"#);
        let err = ctx(&mut b).remove(&names(&["vlc", "firefox"])).unwrap_err();
        assert!(err.starts_with("firefox is not in your package list"));
        assert_eq!(list_of(&b).packages, ["vlc"]);
        assert!(b.fake.calls.is_empty());
    }

    #[test]
    fn update_rebuilds_with_the_new_lock() {
        let mut b = setup("update", EMPTY);
        ctx(&mut b).update().unwrap();
        assert_eq!(std::fs::read_to_string(b.dir.join("flake.lock")).unwrap(), "lock-v2");
        assert!(b.fake.calls.iter().any(|c| c.starts_with("nixos-rebuild switch --flake")));
    }

    #[test]
    fn failed_update_restores_the_lock() {
        let mut b = setup("update-fail", EMPTY);
        b.fake.rebuild_ok = false;
        let err = ctx(&mut b).update().unwrap_err();
        assert_eq!(err, "The update could not be applied. Your system is unchanged.");
        assert_eq!(std::fs::read_to_string(b.dir.join("flake.lock")).unwrap(), "lock-v1");
    }

    #[test]
    fn update_with_nothing_new_does_not_rebuild() {
        let mut b = setup("update-same", EMPTY);
        b.fake.new_lock = Some("lock-v1");
        let mut c = ctx(&mut b);
        c.update().unwrap();
        assert_eq!(c.said.last().unwrap(), "Everything is already up to date.");
        assert!(!b.fake.calls.iter().any(|c| c.starts_with("nixos-rebuild")));
    }

    #[test]
    fn offline_update_changes_nothing() {
        let mut b = setup("update-offline", EMPTY);
        b.fake.update_ok = false;
        assert!(ctx(&mut b).update().unwrap_err().contains("internet"));
        assert_eq!(std::fs::read_to_string(b.dir.join("flake.lock")).unwrap(), "lock-v1");
    }

    #[test]
    fn rollback_brings_back_the_matching_list() {
        let mut b = setup("rollback", r#"{"packages":["kdePackages.kate","vlc"],"unfree":false}"#);
        std::fs::write(b.dir.join("state/packages.json"), r#"{"packages":["vlc"],"unfree":false}"#).unwrap();
        std::fs::write(b.dir.join("state/flake.lock"), "lock-v0").unwrap();
        ctx(&mut b).rollback().unwrap();
        assert_eq!(
            b.fake.calls,
            [
                "nix-env --profile /nix/var/nix/profiles/system --rollback",
                "/nix/var/nix/profiles/system/bin/switch-to-configuration switch"
            ]
        );
        assert_eq!(list_of(&b).packages, ["vlc"]);
        assert_eq!(std::fs::read_to_string(b.dir.join("flake.lock")).unwrap(), "lock-v0");
    }

    #[test]
    fn rollback_never_needs_a_classic_configuration() {
        let mut b = setup("rollback-noconf", EMPTY);
        ctx(&mut b).rollback().unwrap();
        assert!(!b.fake.calls.iter().any(|c| c.starts_with("nixos-rebuild")));
    }

    #[test]
    fn failed_rollback_keeps_the_list() {
        let mut b = setup("rollback-fail", r#"{"packages":["vlc"],"unfree":false}"#);
        std::fs::write(b.dir.join("state/packages.json"), EMPTY).unwrap();
        b.fake.rebuild_ok = false;
        assert!(ctx(&mut b).rollback().is_err());
        assert_eq!(list_of(&b).packages, ["vlc"]);
    }

    #[test]
    fn search_lists_matches_exact_name_first() {
        let mut b = setup("search", r#"{"packages":["vlc"],"unfree":false}"#);
        let mut c = ctx(&mut b);
        c.search("vlc").unwrap();
        assert_eq!(c.said[0], "vlc 3.0 [installed]\n    Media player");
        assert!(c.said.iter().any(|l| l.starts_with("kdePackages.kate 25")));
    }

    #[test]
    fn list_and_unfree_status() {
        let mut b = setup("list", r#"{"packages":["vlc"],"unfree":false}"#);
        let mut c = ctx(&mut b);
        c.list().unwrap();
        c.unfree(None).unwrap();
        assert_eq!(c.said, ["vlc", "Unfree packages are turned off."]);
        assert!(c.unfree(Some("maybe")).is_err());
    }

    #[test]
    fn cannot_turn_unfree_off_while_unfree_packages_fail_to_build() {
        let mut b = setup("unfree-off", r#"{"packages":["steam"],"unfree":true}"#);
        b.fake.rebuild_ok = false;
        let err = ctx(&mut b).unfree(Some("disable")).unwrap_err();
        assert!(err.contains("Remove your unfree packages first"));
        assert!(list_of(&b).unfree);
    }

    #[test]
    fn missing_or_damaged_list_is_explained() {
        let mut b = setup("damaged", "{ not json");
        assert!(ctx(&mut b).list().unwrap_err().contains("is damaged"));
        std::fs::remove_file(b.dir.join("packages.json")).unwrap();
        assert!(ctx(&mut b).list().unwrap_err().contains("Is this a Celestia Linux system?"));
    }
}
