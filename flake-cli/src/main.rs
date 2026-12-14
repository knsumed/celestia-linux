//! flake: install, remove and update software on Celestia Linux.

mod core;

use core::{Ctx, Out, Runner};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const HELP: &str = "\
flake: manage the software of this Celestia Linux system

  sudo flake install <package>...   Install packages
  sudo flake remove <package>...    Remove packages you installed
  sudo flake update                 Update everything (same as: upgrade)
       flake search <word>          Find a package
       flake list                   Show the packages you installed
  sudo flake rollback               Go back to the system before the last change
  sudo flake unfree enable|disable  Allow or forbid unfree software (Steam, Discord…)
       flake unfree                 Show whether unfree software is allowed

Each change rebuilds the system, which takes a few tens of seconds.
";

struct Real;

impl Runner for Real {
    fn run(&mut self, argv: &[&str], capture: bool) -> Out {
        let mut cmd = Command::new(argv[0]);
        cmd.args(&argv[1..]);
        if argv[0] == "nix" {
            cmd.args(["--extra-experimental-features", "nix-command flakes"]);
        }
        if capture {
            match cmd.stderr(Stdio::null()).output() {
                Ok(o) => Out { ok: o.status.success(), stdout: String::from_utf8_lossy(&o.stdout).into_owned() },
                Err(_) => Out { ok: false, stdout: String::new() },
            }
        } else {
            Out { ok: cmd.status().map(|s| s.success()).unwrap_or(false), stdout: String::new() }
        }
    }
}

fn is_root() -> bool {
    Command::new("id").arg("-u").output().map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0").unwrap_or(false)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) => (c.as_str(), r),
        None => {
            print!("{HELP}");
            return;
        }
    };
    if matches!(cmd, "help" | "--help" | "-h") {
        print!("{HELP}");
        return;
    }

    let changes_system = matches!(cmd, "install" | "remove" | "update" | "upgrade" | "rollback")
        || (cmd == "unfree" && matches!(rest.first().map(String::as_str), Some("enable" | "disable")));
    if changes_system && !is_root() {
        eprintln!("This command needs administrator rights. Try:\n  sudo flake {}", args.join(" "));
        std::process::exit(1);
    }

    let dir = PathBuf::from(std::env::var("CELESTIA_DIR").unwrap_or_else(|_| "/etc/celestia".into()));
    let mut runner = Real;
    let mut ctx = Ctx { dir, state_dir: PathBuf::from("/etc/celestia-state"), runner: &mut runner, echo: true, said: Vec::new() };

    let result = match cmd {
        "install" => ctx.install(rest),
        "remove" | "uninstall" => ctx.remove(rest),
        "update" | "upgrade" => ctx.update(),
        "search" => ctx.search(&rest.join(" ")),
        "list" => ctx.list(),
        "rollback" => ctx.rollback(),
        "unfree" => ctx.unfree(rest.first().map(String::as_str)),
        other => {
            eprintln!("flake: unknown command \"{other}\"\n\n{HELP}");
            std::process::exit(2);
        }
    };
    if let Err(msg) = result {
        eprintln!("{msg}");
        std::process::exit(1);
    }
}
