//! celestia-install: the TTY installer for Celestia Linux.

mod app;
mod config;
mod install;
mod system;
mod ui;

use ratatui::crossterm::event::{self, Event, KeyEventKind};
use std::time::Duration;

const HELP: &str = "\
celestia-install: install Celestia Linux from a text console

Usage: celestia-install [--dry-run]

  --dry-run   Try every screen without touching any disk. The install
              step only lists what it would do.
  --help      Show this help.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{HELP}");
        return;
    }
    if let Some(bad) = args.iter().find(|a| !["--dry-run", "--dump-screen"].contains(&a.as_str())) {
        eprintln!("celestia-install: unknown option {bad}\n\n{HELP}");
        std::process::exit(2);
    }
    let dry_run = args.iter().any(|a| a == "--dry-run");

    // Developer aid: print the first screen as JSON cells and exit.
    if args.iter().any(|a| a == "--dump-screen") {
        dump_screen();
        return;
    }

    if !dry_run && !system::is_root() {
        eprintln!("celestia-install must run as root to install.\nTry: sudo celestia-install\nOr look around safely with: celestia-install --dry-run");
        std::process::exit(1);
    }

    let mut app = app::App::new(dry_run);
    let theme = ui::Theme::detect();
    if ui::is_linux_console() {
        ui::set_console_palette(false);
    }
    let mut terminal = match ratatui::try_init() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("celestia-install needs an interactive terminal: {e}");
            std::process::exit(1);
        }
    };
    let result = (|| -> std::io::Result<()> {
        while !app.quit {
            app.tick();
            terminal.draw(|f| ui::draw(f, &app, &theme))?;
            if event::poll(Duration::from_millis(100))? {
                if let Event::Key(key) = event::read()? {
                    if key.kind == KeyEventKind::Press {
                        app.key(key);
                    }
                }
            }
            if let Some(argv) = app.external.take() {
                ratatui::restore();
                let _ = std::process::Command::new(&argv[0]).args(&argv[1..]).status();
                terminal = ratatui::init();
                terminal.clear()?;
                app.after_external();
            }
        }
        Ok(())
    })();
    ratatui::restore();
    if ui::is_linux_console() {
        ui::set_console_palette(true);
    }

    if let Err(e) = result {
        eprintln!("celestia-install: {e}");
        std::process::exit(1);
    }
    if app.wants_reboot() {
        let _ = std::process::Command::new("systemctl").arg("reboot").status();
    }
}

fn dump_screen() {
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut app = app::App::new(true);
    // Script: space-separated keys, e.g. "down down enter text:luna wait".
    for token in std::env::var("CELESTIA_DUMP_KEYS").unwrap_or_default().split_whitespace() {
        let codes: Vec<KeyCode> = match token {
            "up" => vec![KeyCode::Up],
            "down" => vec![KeyCode::Down],
            "enter" => vec![KeyCode::Enter],
            "esc" => vec![KeyCode::Esc],
            "wait" => {
                std::thread::sleep(Duration::from_secs(4));
                app.tick();
                vec![]
            }
            t => t.strip_prefix("text:").unwrap_or(t).chars().map(KeyCode::Char).collect(),
        };
        for code in codes {
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
        }
    }
    let mut terminal = ratatui::Terminal::new(TestBackend::new(98, 30)).unwrap();
    terminal.draw(|f| ui::draw(f, &app, &ui::Theme::truecolor())).unwrap();
    let rgb = |c: Color| match c {
        Color::Rgb(r, g, b) => serde_json::json!([r, g, b]),
        _ => serde_json::Value::Null,
    };
    let buf = terminal.backend().buffer();
    let rows: Vec<Vec<serde_json::Value>> = (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| {
                    let c = &buf[(x, y)];
                    serde_json::json!({
                        "ch": c.symbol(),
                        "fg": rgb(c.fg),
                        "bg": rgb(c.bg),
                        "bold": c.modifier.contains(ratatui::style::Modifier::BOLD),
                    })
                })
                .collect()
        })
        .collect();
    println!("{}", serde_json::to_string(&rows).unwrap());
}
