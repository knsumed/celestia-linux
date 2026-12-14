//! Turns a finished Config into the ordered steps that install the system.

use crate::config::{Config, DiskSetup};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

pub const TARGET: &str = "/mnt";
pub const DISKO_FILE: &str = "/tmp/celestia-disko.nix";
pub const LUKS_KEY_FILE: &str = "/tmp/celestia-luks.key";

/// The flake written to /etc/celestia on the installed system.
pub const SYSTEM_FLAKE: &str = include_str!("../../nix/system-flake.nix");

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Write a file. `secret` contents are never logged.
    Write { path: String, content: String, secret: bool },
    /// Run a program. `stdin` is fed to it and never logged.
    Run { label: String, argv: Vec<String>, stdin: Option<String> },
}

fn run(label: &str, argv: &[&str]) -> Step {
    Step::Run { label: label.into(), argv: argv.iter().map(|s| s.to_string()).collect(), stdin: None }
}

/// Quote a string as a Nix string literal.
fn nix_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace("${", "\\${"))
}

/// The disko layout for "erase the whole disk": a 1 GB EFI partition,
/// an optional swap partition, and ext4 on the rest (inside LUKS when
/// encryption is on).
pub fn disko_nix(cfg: &Config, disk: &str) -> String {
    let root_fs = r#"{ type = "filesystem"; format = "ext4"; mountpoint = "/"; }"#;
    let root = if cfg.encrypt {
        format!(
            "{{ type = \"luks\"; name = \"cryptroot\"; passwordFile = {}; settings.allowDiscards = true; content = {}; }}",
            nix_str(LUKS_KEY_FILE),
            root_fs
        )
    } else {
        root_fs.to_string()
    };
    let swap = match cfg.effective_swap_gb() {
        0 => String::new(),
        gb => format!("        swap = {{ size = \"{gb}G\"; content = {{ type = \"swap\"; }}; }};\n"),
    };
    format!(
        r#"{{
  disko.devices.disk.main = {{
    type = "disk";
    device = {device};
    content = {{
      type = "gpt";
      partitions = {{
        ESP = {{
          size = "1G";
          type = "EF00";
          content = {{ type = "filesystem"; format = "vfat"; mountpoint = "/boot"; mountOptions = [ "umask=0077" ]; }};
        }};
{swap}        root = {{ size = "100%"; content = {root}; }};
      }};
    }};
  }};
}}
"#,
        device = nix_str(disk),
    )
}

/// Every step of the installation, in order. Pure: nothing is executed.
pub fn plan(cfg: &Config) -> Vec<Step> {
    let mut s = Vec::new();
    let etc = format!("{TARGET}/etc/celestia");

    match &cfg.disk {
        DiskSetup::Unset => return s,
        DiskSetup::Erase { disk } => {
            if cfg.encrypt {
                s.push(Step::Write { path: LUKS_KEY_FILE.into(), content: cfg.luks_pass.clone(), secret: true });
            }
            s.push(Step::Write { path: DISKO_FILE.into(), content: disko_nix(cfg, disk), secret: false });
            s.push(run(
                "Partitioning and formatting the disk",
                &["disko", "--mode", "destroy,format,mount", "--yes-wipe-all-disks", DISKO_FILE],
            ));
        }
        DiskSetup::Manual { root, efi, swap } => {
            s.push(run("Formatting the root partition", &["mkfs.ext4", "-F", "-L", "celestia", root]));
            s.push(run("Mounting the root partition", &["mount", root, TARGET]));
            s.push(run("Mounting the EFI partition", &["mount", "--mkdir", "-o", "umask=0077", efi, &format!("{TARGET}/boot")]));
            if let Some(sw) = swap {
                s.push(run("Preparing swap", &["mkswap", sw]));
                s.push(run("Enabling swap", &["swapon", sw]));
            }
        }
    }

    s.push(run("Creating the configuration folder", &["mkdir", "-p", &etc]));
    s.push(run(
        "Detecting hardware",
        &["sh", "-c", &format!("nixos-generate-config --root {TARGET} --show-hardware-config > {etc}/hardware.nix")],
    ));
    s.push(Step::Write { path: format!("{etc}/flake.nix"), content: SYSTEM_FLAKE.into(), secret: false });
    s.push(Step::Write {
        path: format!("{etc}/system.json"),
        content: serde_json::to_string_pretty(&cfg.system_json()).unwrap() + "\n",
        secret: false,
    });
    s.push(Step::Write {
        path: format!("{etc}/packages.json"),
        content: "{\n  \"packages\": [],\n  \"unfree\": false\n}\n".into(),
        secret: false,
    });
    // Lock the versions first: nixos-install must not write flake.lock
    // into the folder it is building from.
    s.push(run(
        "Downloading the package collection",
        &["nix", "--extra-experimental-features", "nix-command flakes", "flake", "lock", &etc],
    ));
    s.push(run(
        "Installing Celestia Linux (this takes a while)",
        &["nixos-install", "--root", TARGET, "--flake", &format!("{etc}#celestia"), "--no-root-passwd", "--no-channel-copy"],
    ));
    s.push(Step::Run {
        label: "Setting the user password".into(),
        argv: ["nixos-enter", "--root", TARGET, "-c", "chpasswd"].iter().map(|x| x.to_string()).collect(),
        stdin: Some(format!("{}:{}\n", cfg.username, cfg.password)),
    });
    // nixos-enter leaves the live system's resolv.conf (or an empty file)
    // behind; the installed system must write its own.
    s.push(run("Cleaning up", &["rm", "-f", &format!("{TARGET}/etc/resolv.conf")]));
    if cfg.encrypt {
        s.push(run("Removing the temporary key file", &["rm", "-f", LUKS_KEY_FILE]));
    }
    s
}

/// Keep what a terminal would show of a line: the text after its last
/// carriage return (progress counters rewrite themselves with \r).
pub fn visible_part(line: &str) -> &str {
    line.trim_end_matches('\r').rsplit('\r').next().unwrap_or("")
}

/// Messages sent to the screen while installing.
pub enum Progress {
    Line(String),
    Finished(Result<(), String>),
}

fn exec(argv: &[String], stdin: &Option<String>, tx: &Sender<Progress>) -> Result<(), String> {
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", argv[0]))?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(data.as_bytes());
    }
    let err = child.stderr.take().unwrap();
    let tx2 = tx.clone();
    let t = std::thread::spawn(move || {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            let _ = tx2.send(Progress::Line(format!("  {}", visible_part(&line))));
        }
    });
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        let _ = tx.send(Progress::Line(format!("  {}", visible_part(&line))));
    }
    let _ = t.join();
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} failed ({status})", argv[0]))
    }
}

/// Run the plan, reporting progress. With `dry_run`, nothing is written
/// or executed: each step is only described.
pub fn execute(steps: Vec<Step>, dry_run: bool, tx: Sender<Progress>) {
    execute_logged(steps, dry_run, tx, None)
}

/// Like `execute`, and also appends every progress line to `log`, ending
/// with "CELESTIA-INSTALL: OK" or "CELESTIA-INSTALL: FAILED: <reason>".
pub fn execute_logged(steps: Vec<Step>, dry_run: bool, screen: Sender<Progress>, log: Option<std::path::PathBuf>) {
    let (tx, rx) = std::sync::mpsc::channel::<Progress>();
    let relay = std::thread::spawn(move || {
        let mut file = log.and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok());
        for msg in rx {
            if let Some(f) = file.as_mut() {
                let line = match &msg {
                    Progress::Line(l) => l.clone(),
                    Progress::Finished(Ok(())) => "CELESTIA-INSTALL: OK".into(),
                    Progress::Finished(Err(e)) => format!("CELESTIA-INSTALL: FAILED: {e}"),
                };
                let _ = writeln!(f, "{line}");
            }
            let _ = screen.send(msg);
        }
    });
    run_steps(steps, dry_run, tx);
    let _ = relay.join();
}

fn run_steps(steps: Vec<Step>, dry_run: bool, tx: Sender<Progress>) {
    let result = (|| {
        for step in &steps {
            match step {
                Step::Write { path, content, secret } => {
                    let _ = tx.send(Progress::Line(format!("Writing {path}")));
                    if dry_run {
                        if !secret {
                            for l in content.lines() {
                                let _ = tx.send(Progress::Line(format!("  | {l}")));
                            }
                        }
                        continue;
                    }
                    std::fs::write(path, content).map_err(|e| format!("could not write {path}: {e}"))?;
                    if *secret {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
                    }
                }
                Step::Run { label, argv, stdin } => {
                    let _ = tx.send(Progress::Line(label.clone()));
                    if dry_run {
                        let _ = tx.send(Progress::Line(format!("  $ {}", argv.join(" "))));
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        continue;
                    }
                    exec(argv, stdin, &tx)?;
                }
            }
        }
        Ok(())
    })();
    let _ = tx.send(Progress::Finished(result));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(disk: DiskSetup) -> Config {
        Config { disk, username: "luna".into(), password: "moonlight".into(), ..Config::default() }
    }

    fn commands(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .filter_map(|s| match s {
                Step::Run { argv, .. } => Some(argv.join(" ")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn erase_plan_partitions_then_installs() {
        let steps = plan(&cfg(DiskSetup::Erase { disk: "/dev/nvme0n1".into() }));
        let cmds = commands(&steps);
        assert_eq!(cmds[0], "disko --mode destroy,format,mount --yes-wipe-all-disks /tmp/celestia-disko.nix");
        let install = cmds.iter().position(|c| c.starts_with("nixos-install")).unwrap();
        assert_eq!(
            cmds[install],
            "nixos-install --root /mnt --flake /mnt/etc/celestia#celestia --no-root-passwd --no-channel-copy"
        );
        assert_eq!(cmds[install + 1], "nixos-enter --root /mnt -c chpasswd");
        assert_eq!(cmds.last().unwrap(), "rm -f /mnt/etc/resolv.conf");
        assert_eq!(cmds[install - 1], "nix --extra-experimental-features nix-command flakes flake lock /mnt/etc/celestia");
        assert!(!cmds.iter().any(|c| c.contains("mkfs")));
    }

    #[test]
    fn password_goes_to_stdin_only() {
        let steps = plan(&cfg(DiskSetup::Erase { disk: "/dev/sda".into() }));
        for s in &steps {
            match s {
                Step::Run { argv, stdin, .. } => {
                    assert!(!argv.join(" ").contains("moonlight"));
                    if argv[0] == "nixos-enter" {
                        assert_eq!(stdin.as_deref(), Some("luna:moonlight\n"));
                    }
                }
                Step::Write { content, .. } => assert!(!content.contains("moonlight")),
            }
        }
    }

    #[test]
    fn plain_disk_layout() {
        let c = cfg(DiskSetup::Erase { disk: "/dev/sda".into() });
        let nix = disko_nix(&c, "/dev/sda");
        assert!(nix.contains(r#"device = "/dev/sda";"#));
        assert!(nix.contains(r#"mountpoint = "/boot""#));
        assert!(nix.contains(r#"format = "ext4"; mountpoint = "/";"#));
        assert!(!nix.contains("luks") && !nix.contains("swap"));
    }

    #[test]
    fn swap_partition_is_added_when_asked() {
        let mut c = cfg(DiskSetup::Erase { disk: "/dev/sda".into() });
        c.swap_gb = 8;
        assert!(disko_nix(&c, "/dev/sda").contains(r#"swap = { size = "8G"; content = { type = "swap"; }; };"#));
    }

    #[test]
    fn encrypted_layout_uses_luks_and_a_secret_key_file() {
        let mut c = cfg(DiskSetup::Erase { disk: "/dev/sda".into() });
        c.encrypt = true;
        c.luks_pass = "sunrise".into();
        c.swap_gb = 8;
        let nix = disko_nix(&c, "/dev/sda");
        assert!(nix.contains(r#"type = "luks"; name = "cryptroot"; passwordFile = "/tmp/celestia-luks.key";"#));
        assert!(!nix.contains("sunrise"));
        assert!(!nix.contains("swap"), "no unencrypted swap beside an encrypted root");
        let steps = plan(&c);
        assert_eq!(
            steps[0],
            Step::Write { path: LUKS_KEY_FILE.into(), content: "sunrise".into(), secret: true }
        );
        assert_eq!(commands(&steps).last().unwrap(), "rm -f /tmp/celestia-luks.key");
    }

    #[test]
    fn manual_plan_formats_only_root() {
        let steps = plan(&cfg(DiskSetup::Manual {
            root: "/dev/sda3".into(),
            efi: "/dev/sda1".into(),
            swap: Some("/dev/sda2".into()),
        }));
        let cmds = commands(&steps);
        assert_eq!(cmds[0], "mkfs.ext4 -F -L celestia /dev/sda3");
        assert_eq!(cmds[1], "mount /dev/sda3 /mnt");
        assert_eq!(cmds[2], "mount --mkdir -o umask=0077 /dev/sda1 /mnt/boot");
        assert_eq!(cmds[3], "mkswap /dev/sda2");
        assert!(!cmds.iter().any(|c| c.starts_with("disko")));
        assert_eq!(cmds.iter().filter(|c| c.starts_with("mkfs")).count(), 1);
    }

    #[test]
    fn device_names_are_quoted_for_nix() {
        assert_eq!(nix_str(r#"a"b${c}"#), r#""a\"b\${c}""#);
    }

    #[test]
    fn log_file_ends_with_the_result() {
        let log = std::env::temp_dir().join(format!("celestia-log-test-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let (tx, rx) = std::sync::mpsc::channel();
        execute_logged(vec![run("Say hi", &["true"])], true, tx, Some(log.clone()));
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.starts_with("Say hi\n"));
        assert!(text.trim_end().ends_with("CELESTIA-INSTALL: OK"));
        assert!(matches!(rx.iter().last(), Some(Progress::Finished(Ok(())))));
        let _ = std::fs::remove_file(&log);
    }

    #[test]
    fn progress_counters_keep_only_their_last_state() {
        assert_eq!(visible_part("remote: 2%\rremote: 50%\rremote: done"), "remote: done");
        assert_eq!(visible_part("building foo\r"), "building foo");
        assert_eq!(visible_part("plain"), "plain");
    }

    #[test]
    fn no_plan_without_a_disk() {
        assert!(plan(&cfg(DiskSetup::Unset)).is_empty());
    }

    #[test]
    fn dry_run_executes_nothing() {
        let (tx, rx) = std::sync::mpsc::channel();
        let marker = "/tmp/celestia-dry-run-test-marker";
        let _ = std::fs::remove_file(marker);
        execute(
            vec![
                Step::Write { path: marker.into(), content: "x".into(), secret: false },
                run("touch", &["touch", marker]),
            ],
            true,
            tx,
        );
        assert!(!std::path::Path::new(marker).exists());
        assert!(matches!(rx.iter().last(), Some(Progress::Finished(Ok(())))));
    }
}
