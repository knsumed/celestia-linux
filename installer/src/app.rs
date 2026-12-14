//! Installer state and what each key press does. No drawing here.

use crate::config::{valid_hostname, valid_username, Config, DiskSetup};
use crate::install::{self, Progress};
use crate::system::{self, human_size, BlockDev};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::mpsc::{channel, Receiver};

pub struct Item {
    pub value: String,
    pub label: String,
    /// Blank line before this entry (start of a group).
    pub gap: bool,
}

fn item(value: &str, label: &str) -> Item {
    Item { value: value.into(), label: label.into(), gap: false }
}

#[derive(Default)]
pub struct ListState {
    pub items: Vec<Item>,
    pub sel: usize,
    pub filter: String,
    pub searching: bool,
}

pub enum ListAction {
    None,
    Enter,
    Back,
}

impl ListState {
    pub fn new(items: Vec<Item>) -> Self {
        ListState { items, ..Default::default() }
    }

    /// Indexes of the items matching the search text.
    pub fn visible(&self) -> Vec<usize> {
        let f = self.filter.to_lowercase();
        let mut v: Vec<usize> = (0..self.items.len())
            .filter(|&i| f.is_empty() || self.items[i].label.to_lowercase().contains(&f))
            .collect();
        // Entries starting with the search text come first.
        if !f.is_empty() {
            v.sort_by_key(|&i| !self.items[i].label.to_lowercase().starts_with(&f));
        }
        v
    }

    pub fn selected(&self) -> Option<&Item> {
        self.visible().get(self.sel).map(|&i| &self.items[i])
    }

    pub fn select_value(&mut self, value: &str) {
        if let Some(i) = self.items.iter().position(|it| it.value == value) {
            self.sel = i;
        }
    }

    fn step(&mut self, delta: isize) {
        let n = self.visible().len() as isize;
        if n > 0 {
            self.sel = (self.sel as isize + delta).clamp(0, n - 1) as usize;
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> ListAction {
        match key.code {
            KeyCode::Up => self.step(-1),
            KeyCode::Down => self.step(1),
            KeyCode::PageUp => self.step(-10),
            KeyCode::PageDown => self.step(10),
            KeyCode::Home => self.sel = 0,
            KeyCode::End => self.step(isize::MAX / 2),
            KeyCode::Enter => {
                self.searching = false;
                if self.selected().is_some() {
                    return ListAction::Enter;
                }
            }
            KeyCode::Esc => {
                if self.searching || !self.filter.is_empty() {
                    self.searching = false;
                    self.filter.clear();
                    self.sel = 0;
                } else {
                    return ListAction::Back;
                }
            }
            KeyCode::Backspace if self.searching => {
                self.filter.pop();
                self.sel = 0;
            }
            KeyCode::Char(c) if self.searching => {
                self.filter.push(c);
                self.sel = 0;
            }
            KeyCode::Char('/') => self.searching = true,
            KeyCode::Char('k') => self.step(-1),
            KeyCode::Char('j') => self.step(1),
            _ => {}
        }
        ListAction::None
    }
}

/// A list the user picks one value from.
pub enum Pick {
    Wifi,
    Keymap,
    Language,
    Timezone,
    DiskMode,
    Disk,
    RootPart,
    EfiPart { root: String },
    SwapPart { root: String, efi: String },
    Encrypt,
    Swap,
    Confirm,
}

impl Pick {
    pub fn title(&self) -> &'static str {
        match self {
            Pick::Wifi => "Internet connection",
            Pick::Keymap => "Keyboard layout",
            Pick::Language => "Language",
            Pick::Timezone => "Timezone",
            Pick::DiskMode | Pick::Disk => "Disk configuration",
            Pick::RootPart => "Disk configuration: root partition",
            Pick::EfiPart { .. } => "Disk configuration: EFI partition",
            Pick::SwapPart { .. } => "Disk configuration: swap partition",
            Pick::Encrypt => "Disk encryption",
            Pick::Swap => "Swap",
            Pick::Confirm => "Install Celestia Linux",
        }
    }

    pub fn hint(&self) -> Vec<String> {
        let lines: &[&str] = match self {
            Pick::Wifi => &["Choose a Wi-Fi network.", "", "A wired connection is used automatically", "when a cable is plugged in."],
            Pick::Keymap => &["Choose the layout printed on your keyboard.", "", "It is used in this installer, at the login", "screen and on the desktop."],
            Pick::Language => &["Choose the language of the installed system:", "desktop, applications, dates and numbers.", "", "This installer itself stays in English.", "", "Press / and type to search."],
            Pick::Timezone => &["Choose your time zone.", "", "Press / and type a city to search."],
            Pick::DiskMode => &[
                "Erase a whole disk: Celestia partitions it",
                "for you. Everything on that disk is lost.",
                "",
                "Manual partitioning: you prepare the",
                "partitions yourself (for example with",
                "cfdisk in another console), then pick them",
                "here.",
            ],
            Pick::Disk => &["Choose the disk to erase.", "", "Nothing is written until you confirm", "on the Install screen."],
            Pick::RootPart => &["Choose the partition that will hold the", "system. It will be formatted as ext4.", "", "At least 20 GB is recommended."],
            Pick::EfiPart { .. } => &["Choose the EFI system partition (FAT32).", "It is mounted at /boot and not formatted."],
            Pick::SwapPart { .. } => &["Choose a swap partition, or none.", "", "Compressed in-memory swap (zram) is always", "enabled."],
            Pick::Encrypt => &[
                "Encrypt the system with LUKS.",
                "",
                "You type a passphrase at every boot. If you",
                "forget it, the data cannot be recovered.",
                "",
                "Only with \"Erase a whole disk\".",
            ],
            Pick::Swap => &[
                "Compressed in-memory swap (zram) is always",
                "enabled and is enough for most machines.",
                "",
                "Add a swap partition if you want more.",
                "It is not created on an encrypted disk.",
            ],
            Pick::Confirm => &[],
        };
        lines.iter().map(|s| s.to_string()).collect()
    }
}

/// A line of text the user types.
pub enum Field {
    WifiPass { ssid: String },
    LuksPass,
    LuksPass2 { first: String },
    Hostname,
    Username,
    Fullname { user: String },
    Password { user: String, full: String },
    Password2 { user: String, full: String, first: String },
}

impl Field {
    pub fn title(&self) -> &'static str {
        match self {
            Field::WifiPass { .. } => "Internet connection",
            Field::LuksPass | Field::LuksPass2 { .. } => "Disk encryption",
            Field::Hostname => "Hostname",
            _ => "User account",
        }
    }

    pub fn label(&self) -> String {
        match self {
            Field::WifiPass { ssid } => format!("Password for {ssid}"),
            Field::LuksPass => "Encryption passphrase".into(),
            Field::LuksPass2 { .. } => "Repeat the passphrase".into(),
            Field::Hostname => "Hostname".into(),
            Field::Username => "Username".into(),
            Field::Fullname { .. } => "Full name (optional)".into(),
            Field::Password { .. } => "Password".into(),
            Field::Password2 { .. } => "Repeat the password".into(),
        }
    }

    pub fn hint(&self) -> &'static str {
        match self {
            Field::Hostname => "The name of this computer on the network. Letters, digits and hyphens.",
            Field::Username => "Lowercase letters, digits, - and _. This account can use sudo.",
            Field::Fullname { .. } => "Shown on the login screen. Leave empty to skip.",
            Field::LuksPass => "Asked at every boot. It cannot be recovered if forgotten.",
            _ => "",
        }
    }

    pub fn secret(&self) -> bool {
        matches!(
            self,
            Field::WifiPass { .. } | Field::LuksPass | Field::LuksPass2 { .. } | Field::Password { .. } | Field::Password2 { .. }
        )
    }
}

pub enum Mode {
    Menu,
    Pick { what: Pick, list: ListState },
    Text { field: Field, buf: String, err: Option<String> },
    Install { log: Vec<String>, result: Option<Result<(), String>> },
}

pub struct App {
    pub cfg: Config,
    pub dry_run: bool,
    pub menu: ListState,
    pub mode: Mode,
    /// Message shown in the Info box until the selection moves.
    pub notice: Vec<String>,
    pub quit: bool,
    /// A full-screen program to run in place of the installer, such as
    /// nmtui-connect; the main loop runs it, then calls `after_external`.
    pub external: Option<Vec<String>>,
    rx: Option<Receiver<Progress>>,
}

fn dev_label(d: &BlockDev) -> String {
    let extra = if d.is_disk { d.model.as_str() } else { d.fstype.as_str() };
    format!("{}  {}  {}", d.path, human_size(d.size), extra).trim_end().to_string()
}

impl App {
    pub fn new(dry_run: bool) -> Self {
        let mut items = vec![
            item("net", "Internet connection"),
            item("keymap", "Keyboard layout"),
            item("lang", "Language"),
            item("tz", "Timezone"),
            item("disk", "Disk configuration"),
            item("crypt", "Disk encryption"),
            item("swap", "Swap"),
            item("host", "Hostname"),
            item("user", "User account"),
            item("install", "Install"),
            item("quit", "Quit"),
        ];
        for v in ["keymap", "disk", "host", "install"] {
            items.iter_mut().find(|i| i.value == v).unwrap().gap = true;
        }
        App {
            cfg: Config::default(),
            dry_run,
            menu: ListState::new(items),
            mode: Mode::Menu,
            notice: Vec::new(),
            quit: false,
            external: None,
            rx: None,
        }
    }

    fn pick(&mut self, what: Pick, items: Vec<Item>, current: &str) {
        let mut list = ListState::new(items);
        list.select_value(current);
        self.mode = Mode::Pick { what, list };
    }

    fn text(&mut self, field: Field, initial: &str) {
        self.mode = Mode::Text { field, buf: initial.into(), err: None };
    }

    fn back_to_menu(&mut self, notice: &str) {
        self.mode = Mode::Menu;
        self.notice = if notice.is_empty() { Vec::new() } else { vec![notice.into()] };
    }

    fn partitions(&self, exclude: &[&str]) -> Vec<Item> {
        system::block_devices(self.dry_run)
            .iter()
            .filter(|d| !d.is_disk && !exclude.contains(&d.path.as_str()))
            .map(|d| item(&d.path, &dev_label(d)))
            .collect()
    }

    /// What the Info box says about a menu entry.
    pub fn info(&self, entry: &str) -> Vec<String> {
        let c = &self.cfg;
        match entry {
            "net" => vec!["Connect to the internet.".into(), "".into(), "The system is downloaded during".into(), "installation.".into()],
            "keymap" => {
                let name = system::KEYMAPS.iter().find(|k| k.0 == c.keymap).map(|k| k.1).unwrap_or("");
                vec![format!("Keyboard layout: {} ({})", c.keymap, name)]
            }
            "lang" => {
                let name = system::LANGUAGES.iter().find(|l| l.0 == c.locale).map(|l| l.1).unwrap_or("");
                vec![format!("Language: {name}"), format!("Locale:   {}", c.locale)]
            }
            "tz" => vec![format!("Timezone: {}", c.timezone)],
            "disk" => match &c.disk {
                DiskSetup::Unset => vec!["Disk: not configured".into()],
                DiskSetup::Erase { disk } => vec![format!("Erase whole disk: {disk}"), "".into(), "Layout: 1 GB EFI, ext4 root".into()],
                DiskSetup::Manual { root, efi, swap } => vec![
                    "Manual partitioning".into(),
                    format!("Root (formatted): {root}"),
                    format!("EFI (kept):       {efi}"),
                    format!("Swap:             {}", swap.as_deref().unwrap_or("none")),
                ],
            },
            "crypt" => vec![format!("Disk encryption: {}", if c.encrypt { "on (LUKS)" } else { "off" })],
            "swap" => {
                let mut v = vec!["Swap: zram (compressed, in memory)".into()];
                if c.swap_gb > 0 {
                    v.push(format!("      + {} GB swap partition", c.swap_gb));
                    if c.encrypt {
                        v.push("      (skipped: the disk is encrypted)".into());
                    }
                }
                v
            }
            "host" => vec![format!("Hostname: {}", c.hostname)],
            "user" => {
                if c.username.is_empty() {
                    vec!["User account: not created".into()]
                } else {
                    vec![
                        format!("User: {}", c.username),
                        format!("Name: {}", if c.fullname.is_empty() { "-" } else { &c.fullname }),
                        "Password: set".into(),
                        "Administrator (sudo): yes".into(),
                    ]
                }
            }
            "install" => {
                let p = c.problems();
                if p.is_empty() {
                    vec!["Ready to install.".into(), "".into(), "You will be asked to confirm before".into(), "anything is written to the disk.".into()]
                } else {
                    let mut v = vec!["Still to configure:".into(), "".into()];
                    v.extend(p.into_iter().map(|l| format!("- {l}")));
                    v
                }
            }
            "quit" => vec!["Leave the installer without installing.".into()],
            _ => Vec::new(),
        }
    }

    /// Summary shown on the confirmation screen.
    pub fn summary(&self) -> Vec<String> {
        let mut v = vec!["This will be written to the disk:".into(), "".into()];
        for e in ["disk", "crypt", "swap", "keymap", "lang", "tz", "host", "user"] {
            v.extend(self.info(e).into_iter().filter(|l| !l.is_empty() && !l.starts_with("Password")));
        }
        v
    }

    fn open_wifi(&mut self) {
        let nets = system::wifi_list();
        if nets.is_empty() {
            if system::has_wifi_device() {
                // The card is there but our scan sees nothing: hand over to
                // NetworkManager's own tool (hidden networks, other security).
                self.external = Some(vec!["nmtui-connect".into()]);
            } else {
                self.notice = vec![
                    "No internet connection, and no Wi-Fi card".into(),
                    "was found on this computer.".into(),
                    "".into(),
                    "Plug in a network cable, then select this".into(),
                    "entry again.".into(),
                ];
            }
            return;
        }
        let mut items: Vec<Item> = nets
            .iter()
            .map(|w| {
                let lock = if w.security.is_empty() { "open" } else { &w.security };
                Item { value: format!("{}\n{}", w.ssid, w.security), label: format!("{}  {}%  {}", w.ssid, w.signal, lock), gap: false }
            })
            .collect();
        items.push(Item { value: "\nrescan".into(), label: "Scan again".into(), gap: true });
        items.push(Item { value: "\nnmtui".into(), label: "Other network…".into(), gap: false });
        self.pick(Pick::Wifi, items, "");
    }

    fn menu_enter(&mut self, entry: &str) {
        self.notice.clear();
        match entry {
            "net" => {
                if system::online() {
                    self.notice = vec!["Connected to the internet.".into()];
                } else {
                    self.open_wifi();
                }
            }
            "keymap" => {
                let items = system::KEYMAPS.iter().map(|(c, n)| item(c, &format!("{n} ({c})"))).collect();
                let cur = self.cfg.keymap.clone();
                self.pick(Pick::Keymap, items, &cur);
            }
            "lang" => {
                let items = system::LANGUAGES.iter().map(|(c, n)| item(c, n)).collect();
                let cur = self.cfg.locale.clone();
                self.pick(Pick::Language, items, &cur);
            }
            "tz" => {
                let items = system::timezones().iter().map(|z| item(z, z)).collect();
                let cur = self.cfg.timezone.clone();
                self.pick(Pick::Timezone, items, &cur);
            }
            "disk" => self.pick(
                Pick::DiskMode,
                vec![item("erase", "Erase a whole disk"), item("manual", "Manual partitioning")],
                if matches!(self.cfg.disk, DiskSetup::Manual { .. }) { "manual" } else { "erase" },
            ),
            "crypt" => self.pick(
                Pick::Encrypt,
                vec![item("off", "Off"), item("on", "On (LUKS)")],
                if self.cfg.encrypt { "on" } else { "off" },
            ),
            "swap" => {
                let cur = self.cfg.swap_gb.to_string();
                self.pick(
                    Pick::Swap,
                    vec![
                        item("0", "zram only (default)"),
                        item("4", "zram + 4 GB swap partition"),
                        item("8", "zram + 8 GB swap partition"),
                        item("16", "zram + 16 GB swap partition"),
                    ],
                    &cur,
                );
            }
            "host" => {
                let cur = self.cfg.hostname.clone();
                self.text(Field::Hostname, &cur);
            }
            "user" => {
                let cur = self.cfg.username.clone();
                self.text(Field::Username, &cur);
            }
            "install" => {
                let mut problems = self.cfg.problems();
                if !self.dry_run && !system::online() {
                    problems.insert(0, "Internet connection: not connected.".into());
                }
                if !problems.is_empty() {
                    self.notice = vec!["Cannot install yet:".into(), "".into()];
                    self.notice.extend(problems.into_iter().map(|l| format!("- {l}")));
                    return;
                }
                let go = if matches!(self.cfg.disk, DiskSetup::Erase { .. }) { "Erase and install" } else { "Format and install" };
                self.pick(Pick::Confirm, vec![item("back", "Go back"), item("install", go)], "back");
            }
            "quit" => self.quit = true,
            _ => {}
        }
    }

    fn pick_enter(&mut self, what: Pick, value: String) {
        match what {
            Pick::Wifi => {
                let (ssid, security) = value.split_once('\n').unwrap_or((&value, ""));
                if ssid.is_empty() && security == "nmtui" {
                    self.mode = Mode::Menu;
                    self.external = Some(vec!["nmtui-connect".into()]);
                } else if ssid.is_empty() {
                    self.mode = Mode::Menu;
                    self.open_wifi();
                } else if security.is_empty() {
                    match system::wifi_connect(ssid, "") {
                        Ok(()) => self.back_to_menu(&format!("Connected to {ssid}.")),
                        Err(e) => self.back_to_menu(&format!("Could not connect to {ssid}: {e}")),
                    }
                } else {
                    self.text(Field::WifiPass { ssid: ssid.into() }, "");
                }
            }
            Pick::Keymap => {
                system::load_keymap(&value);
                self.cfg.keymap = value;
                self.back_to_menu("");
            }
            Pick::Language => {
                self.cfg.locale = value;
                self.back_to_menu("");
            }
            Pick::Timezone => {
                self.cfg.timezone = value;
                self.back_to_menu("");
            }
            Pick::DiskMode => {
                let devs = system::block_devices(self.dry_run);
                if value == "erase" {
                    let items: Vec<Item> = devs.iter().filter(|d| d.is_disk).map(|d| item(&d.path, &dev_label(d))).collect();
                    if items.is_empty() {
                        return self.back_to_menu("No disk found on this machine.");
                    }
                    self.pick(Pick::Disk, items, "");
                } else {
                    let items = self.partitions(&[]);
                    if items.len() < 2 {
                        return self.back_to_menu("Manual partitioning needs at least a root and an EFI partition. Create them first (cfdisk), then come back.");
                    }
                    self.pick(Pick::RootPart, items, "");
                }
            }
            Pick::Disk => {
                self.cfg.disk = DiskSetup::Erase { disk: value };
                self.back_to_menu("");
            }
            Pick::RootPart => {
                let items = self.partitions(&[&value]);
                let efi_guess = system::block_devices(self.dry_run)
                    .iter()
                    .find(|d| !d.is_disk && d.fstype == "vfat" && d.path != value)
                    .map(|d| d.path.clone())
                    .unwrap_or_default();
                self.pick(Pick::EfiPart { root: value }, items, &efi_guess);
            }
            Pick::EfiPart { root } => {
                let mut items = vec![item("", "No swap partition")];
                items.extend(self.partitions(&[&root, &value]));
                self.pick(Pick::SwapPart { root, efi: value }, items, "");
            }
            Pick::SwapPart { root, efi } => {
                self.cfg.disk = DiskSetup::Manual { root, efi, swap: (!value.is_empty()).then_some(value) };
                self.back_to_menu("");
            }
            Pick::Encrypt => {
                if value == "on" {
                    self.text(Field::LuksPass, "");
                } else {
                    self.cfg.encrypt = false;
                    self.cfg.luks_pass.clear();
                    self.back_to_menu("");
                }
            }
            Pick::Swap => {
                self.cfg.swap_gb = value.parse().unwrap_or(0);
                self.back_to_menu("");
            }
            Pick::Confirm => {
                if value == "install" {
                    self.start_install();
                } else {
                    self.back_to_menu("");
                }
            }
        }
    }

    fn text_enter(&mut self, field: Field, buf: String) {
        let fail = |app: &mut App, field: Field, buf: String, msg: &str| {
            app.mode = Mode::Text { field, buf, err: Some(msg.into()) };
        };
        match field {
            Field::WifiPass { ssid } => match system::wifi_connect(&ssid, &buf) {
                Ok(()) => self.back_to_menu(&format!("Connected to {ssid}.")),
                Err(e) => fail(self, Field::WifiPass { ssid }, String::new(), &format!("Could not connect: {e}")),
            },
            Field::LuksPass => {
                if buf.is_empty() {
                    fail(self, Field::LuksPass, buf, "The passphrase cannot be empty.");
                } else {
                    self.text(Field::LuksPass2 { first: buf }, "");
                }
            }
            Field::LuksPass2 { first } => {
                if buf == first {
                    self.cfg.encrypt = true;
                    self.cfg.luks_pass = buf;
                    self.back_to_menu("");
                } else {
                    fail(self, Field::LuksPass, String::new(), "The passphrases do not match. Try again.");
                }
            }
            Field::Hostname => {
                if valid_hostname(&buf) {
                    self.cfg.hostname = buf;
                    self.back_to_menu("");
                } else {
                    fail(self, Field::Hostname, buf, "Use letters, digits and hyphens only (63 at most).");
                }
            }
            Field::Username => {
                if valid_username(&buf) {
                    let full = self.cfg.fullname.clone();
                    self.text(Field::Fullname { user: buf }, &full);
                } else {
                    fail(self, Field::Username, buf, "Start with a lowercase letter; then lowercase letters, digits, - or _.");
                }
            }
            Field::Fullname { user } => self.text(Field::Password { user, full: buf.trim().to_string() }, ""),
            Field::Password { user, full } => {
                if buf.is_empty() {
                    fail(self, Field::Password { user, full }, buf, "The password cannot be empty.");
                } else {
                    self.text(Field::Password2 { user, full, first: buf }, "");
                }
            }
            Field::Password2 { user, full, first } => {
                if buf == first {
                    self.cfg.username = user;
                    self.cfg.fullname = full;
                    self.cfg.password = buf;
                    self.back_to_menu("");
                } else {
                    fail(self, Field::Password { user, full }, String::new(), "The passwords do not match. Try again.");
                }
            }
        }
    }

    fn start_install(&mut self) {
        let (tx, rx) = channel();
        let steps = install::plan(&self.cfg);
        let dry = self.dry_run;
        let log = (!dry).then(|| std::path::PathBuf::from("/tmp/celestia-install.log"));
        std::thread::spawn(move || install::execute_logged(steps, dry, tx, log));
        self.rx = Some(rx);
        let mut log = Vec::new();
        if dry {
            log.push("DRY RUN: nothing is written or executed.".into());
        }
        self.mode = Mode::Install { log, result: None };
    }

    /// Back from an external program: say whether we are online now.
    pub fn after_external(&mut self) {
        self.mode = Mode::Menu;
        self.notice = if system::online() {
            vec!["Connected to the internet.".into()]
        } else {
            vec!["Still not connected to the internet.".into(), "".into(), "Select this entry to try again, or plug".into(), "in a network cable.".into()]
        };
    }

    /// Collect progress from the installation thread.
    pub fn tick(&mut self) {
        if let (Mode::Install { log, result }, Some(rx)) = (&mut self.mode, &self.rx) {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    Progress::Line(l) => log.push(l),
                    Progress::Finished(r) => *result = Some(r),
                }
            }
        }
    }

    /// True once a real installation succeeded and the user asked to reboot.
    pub fn wants_reboot(&self) -> bool {
        self.quit && !self.dry_run && matches!(&self.mode, Mode::Install { result: Some(Ok(())), .. })
    }

    pub fn key(&mut self, key: KeyEvent) {
        let installing = matches!(&self.mode, Mode::Install { result: None, .. });
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            // Never interrupt a disk being written.
            if !installing || self.dry_run {
                self.quit = true;
            }
            return;
        }
        match std::mem::replace(&mut self.mode, Mode::Menu) {
            Mode::Menu => {
                let before = self.menu.sel;
                if let ListAction::Enter = self.menu.key(key) {
                    let entry = self.menu.selected().map(|i| i.value.clone()).unwrap_or_default();
                    self.menu.filter.clear();
                    self.menu.select_value(&entry);
                    self.menu_enter(&entry);
                } else if self.menu.sel != before {
                    self.notice.clear();
                }
            }
            Mode::Pick { what, mut list } => match list.key(key) {
                ListAction::Enter => {
                    let value = list.selected().map(|i| i.value.clone()).unwrap_or_default();
                    self.pick_enter(what, value);
                }
                ListAction::Back => self.back_to_menu(""),
                ListAction::None => self.mode = Mode::Pick { what, list },
            },
            Mode::Text { field, mut buf, err } => match key.code {
                KeyCode::Enter => self.text_enter(field, buf),
                KeyCode::Esc => self.back_to_menu(""),
                KeyCode::Backspace => {
                    buf.pop();
                    self.mode = Mode::Text { field, buf, err: None };
                }
                KeyCode::Char(c) => {
                    buf.push(c);
                    self.mode = Mode::Text { field, buf, err: None };
                }
                _ => self.mode = Mode::Text { field, buf, err },
            },
            Mode::Install { log, result } => {
                let done = result.is_some();
                let ok = matches!(result, Some(Ok(())));
                self.mode = Mode::Install { log, result };
                if done && matches!(key.code, KeyCode::Enter | KeyCode::Esc) {
                    if ok {
                        self.quit = true;
                    } else {
                        self.back_to_menu("The installation failed. Check the settings and try again.");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn type_text(app: &mut App, s: &str) {
        for c in s.chars() {
            press(app, KeyCode::Char(c));
        }
        press(app, KeyCode::Enter);
    }

    fn go_to(app: &mut App, entry: &str) {
        app.menu.select_value(entry);
        press(app, KeyCode::Enter);
    }

    #[test]
    fn menu_has_the_celestia_entries_in_groups() {
        let app = App::new(true);
        let labels: Vec<&str> = app.menu.items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Internet connection", "Keyboard layout", "Language", "Timezone", "Disk configuration", "Disk encryption", "Swap", "Hostname", "User account", "Install", "Quit"]
        );
        let gaps: Vec<&str> = app.menu.items.iter().filter(|i| i.gap).map(|i| i.label.as_str()).collect();
        assert_eq!(gaps, ["Keyboard layout", "Disk configuration", "Hostname", "Install"]);
    }

    #[test]
    fn timezone_info_matches_the_reference_screen() {
        assert_eq!(App::new(true).info("tz"), vec!["Timezone: UTC"]);
    }

    #[test]
    fn search_filters_and_enter_selects() {
        let mut app = App::new(true);
        go_to(&mut app, "keymap");
        press(&mut app, KeyCode::Char('/'));
        for c in "azerty".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.cfg.keymap, "fr");
        assert!(matches!(app.mode, Mode::Menu));
    }

    #[test]
    fn user_account_flow_sets_everything_only_when_passwords_match() {
        let mut app = App::new(true);
        go_to(&mut app, "user");
        type_text(&mut app, "luna");
        type_text(&mut app, "Luna Moon");
        type_text(&mut app, "abc");
        type_text(&mut app, "abd");
        assert!(app.cfg.username.is_empty(), "mismatch must not save the account");
        assert!(matches!(&app.mode, Mode::Text { field: Field::Password { .. }, err: Some(_), .. }));
        type_text(&mut app, "abc");
        type_text(&mut app, "abc");
        assert_eq!((app.cfg.username.as_str(), app.cfg.fullname.as_str(), app.cfg.password.as_str()), ("luna", "Luna Moon", "abc"));
    }

    #[test]
    fn language_can_be_searched_and_chosen() {
        let mut app = App::new(true);
        go_to(&mut app, "lang");
        press(&mut app, KeyCode::Char('/'));
        for c in "french (fr".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.cfg.locale, "fr_FR.UTF-8");
        assert_eq!(app.info("lang")[0], "Language: French (France)");
    }

    #[test]
    fn search_puts_entries_starting_with_the_text_first() {
        let mut app = App::new(true);
        go_to(&mut app, "lang");
        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('f'));
        press(&mut app, KeyCode::Char('r'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.cfg.locale, "fr_FR.UTF-8", "not English (South Africa)");
    }

    #[test]
    fn bad_username_is_refused_with_a_message() {
        let mut app = App::new(true);
        go_to(&mut app, "user");
        type_text(&mut app, "Bad Name");
        assert!(matches!(&app.mode, Mode::Text { field: Field::Username, err: Some(_), .. }));
    }

    #[test]
    fn encryption_flow() {
        let mut app = App::new(true);
        go_to(&mut app, "crypt");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        type_text(&mut app, "sun");
        type_text(&mut app, "sun");
        assert!(app.cfg.encrypt);
        assert_eq!(app.cfg.luks_pass, "sun");
        go_to(&mut app, "crypt");
        press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Enter);
        assert!(!app.cfg.encrypt && app.cfg.luks_pass.is_empty());
    }

    #[test]
    fn install_is_refused_until_configured() {
        let mut app = App::new(true);
        go_to(&mut app, "install");
        assert!(matches!(app.mode, Mode::Menu));
        assert_eq!(app.notice[0], "Cannot install yet:");
    }

    #[test]
    fn confirm_defaults_to_go_back() {
        let mut app = App::new(true);
        app.cfg.disk = DiskSetup::Erase { disk: "/dev/sda".into() };
        app.cfg.username = "luna".into();
        app.cfg.password = "x".into();
        go_to(&mut app, "install");
        match &app.mode {
            Mode::Pick { what: Pick::Confirm, list } => {
                assert_eq!(list.selected().unwrap().label, "Go back");
                assert_eq!(list.items[1].label, "Erase and install");
                assert!(app.summary().contains(&"Erase whole disk: /dev/sda".to_string()));
            }
            _ => panic!("expected the confirmation screen"),
        }
        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.mode, Mode::Menu));
    }

    #[test]
    fn dry_run_install_finishes_and_never_asks_for_reboot() {
        let mut app = App::new(true);
        app.cfg.disk = DiskSetup::Erase { disk: "/dev/sda".into() };
        app.cfg.username = "luna".into();
        app.cfg.password = "x".into();
        go_to(&mut app, "install");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        for _ in 0..100 {
            app.tick();
            if matches!(&app.mode, Mode::Install { result: Some(_), .. }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(matches!(&app.mode, Mode::Install { result: Some(Ok(())), .. }));
        press(&mut app, KeyCode::Enter);
        assert!(app.quit && !app.wants_reboot());
    }
}
