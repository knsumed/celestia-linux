//! Questions asked to the running machine: network, disks, time zones.

use serde_json::Value;
use std::process::Command;

fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn is_root() -> bool {
    output("id", &["-u"]).map(|s| s.trim() == "0").unwrap_or(false)
}

pub fn online() -> bool {
    if let Some(s) = output("nmcli", &["-t", "-f", "CONNECTIVITY", "general"]) {
        if s.trim() == "full" {
            return true;
        }
    }
    // A TCP connection to the binary cache: works where ping is blocked
    // (many virtual machines and some networks drop ICMP).
    use std::net::{TcpStream, ToSocketAddrs};
    let Ok(addrs) = "cache.nixos.org:443".to_socket_addrs() else { return false };
    addrs.into_iter().any(|a| TcpStream::connect_timeout(&a, std::time::Duration::from_secs(4)).is_ok())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wifi {
    pub ssid: String,
    pub signal: String,
    pub security: String,
}

/// Parse `nmcli -t -f SSID,SIGNAL,SECURITY dev wifi list`. The SSID may
/// itself contain escaped colons, so fields are split from the right.
pub fn parse_wifi(text: &str) -> Vec<Wifi> {
    let mut seen = Vec::new();
    for line in text.lines() {
        let mut parts = line.rsplitn(3, ':');
        let (Some(security), Some(signal), Some(ssid)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let ssid = ssid.replace("\\:", ":");
        if ssid.is_empty() || seen.iter().any(|w: &Wifi| w.ssid == ssid) {
            continue;
        }
        seen.push(Wifi { ssid, signal: signal.into(), security: security.into() });
    }
    seen
}

/// Wi-Fi networks in range. Just after boot a scan can come back empty,
/// so the radio is switched on and the scan retried for a few seconds.
pub fn wifi_list() -> Vec<Wifi> {
    let _ = output("nmcli", &["radio", "wifi", "on"]);
    for attempt in 0..4 {
        if attempt > 0 {
            let _ = output("nmcli", &["dev", "wifi", "rescan"]);
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
        let nets = output("nmcli", &["-t", "-f", "SSID,SIGNAL,SECURITY", "dev", "wifi", "list", "--rescan", "yes"])
            .map(|s| parse_wifi(&s))
            .unwrap_or_default();
        if !nets.is_empty() {
            return nets;
        }
    }
    Vec::new()
}

/// True when the machine has a Wi-Fi device NetworkManager can use.
pub fn has_wifi_device() -> bool {
    output("nmcli", &["-t", "-f", "TYPE", "device"]).map(|s| s.lines().any(|l| l == "wifi")).unwrap_or(false)
}

pub fn wifi_connect(ssid: &str, password: &str) -> Result<(), String> {
    let mut args = vec!["dev", "wifi", "connect", ssid];
    if !password.is_empty() {
        args.extend(["password", password]);
    }
    let out = Command::new("nmcli").args(&args).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn timezones() -> Vec<String> {
    if let Some(s) = output("timedatectl", &["list-timezones"]) {
        let v: Vec<String> = s.lines().map(str::to_string).filter(|l| !l.is_empty()).collect();
        if !v.is_empty() {
            return v;
        }
    }
    // Every zone file of the time zone database, aliases included.
    fn walk(dir: &std::path::Path, prefix: &str, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
                continue; // posix/, right/, *.tab, leapseconds…
            }
            let full = format!("{prefix}{name}");
            if e.path().is_dir() {
                walk(&e.path(), &format!("{full}/"), out);
            } else {
                out.push(full);
            }
        }
    }
    let tzdir = std::env::var("TZDIR").unwrap_or_default();
    for dir in [tzdir.as_str(), "/etc/zoneinfo", "/usr/share/zoneinfo"] {
        if dir.is_empty() {
            continue;
        }
        let mut v = Vec::new();
        walk(std::path::Path::new(dir), "", &mut v);
        v.retain(|z| z.contains('/') || z == "UTC");
        v.sort();
        if v.len() > 50 {
            return v;
        }
    }
    if let Ok(tab) = std::fs::read_to_string("/usr/share/zoneinfo/zone1970.tab") {
        let mut v: Vec<String> = tab
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split('\t').nth(2).map(str::to_string))
            .collect();
        v.push("UTC".into());
        v.sort();
        if v.len() > 1 {
            return v;
        }
    }
    ["UTC", "Europe/Paris", "Europe/London", "Europe/Berlin", "America/New_York", "America/Los_Angeles", "Asia/Tokyo"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Keyboard layouts as (XKB layout, optionally followed by -variant; name).
pub const KEYMAPS: &[(&str, &str)] = &[
    ("us", "English (US)"),
    ("us-intl", "English (US, international with dead keys)"),
    ("us-altgr-intl", "English (US, international AltGr)"),
    ("us-dvorak", "English (Dvorak)"),
    ("us-colemak", "English (Colemak)"),
    ("us-workman", "English (Workman)"),
    ("gb", "English (UK)"),
    ("gb-extd", "English (UK, extended)"),
    ("ie", "Irish"),
    ("au", "English (Australia)"),
    ("nz", "English (New Zealand)"),
    ("za", "English (South Africa)"),
    ("ca", "French (Canada)"),
    ("ca-eng", "English (Canada)"),
    ("ca-multix", "Canadian (CSA)"),
    ("fr", "French (AZERTY)"),
    ("fr-oss", "French (alternative)"),
    ("fr-bepo", "French (BEPO)"),
    ("fr-mac", "French (Macintosh)"),
    ("be", "Belgian"),
    ("ch", "German (Switzerland)"),
    ("ch-fr", "French (Switzerland)"),
    ("de", "German"),
    ("de-nodeadkeys", "German (no dead keys)"),
    ("de-neo", "German (Neo 2)"),
    ("at", "German (Austria)"),
    ("nl", "Dutch"),
    ("es", "Spanish"),
    ("es-cat", "Catalan (Spain)"),
    ("latam", "Spanish (Latin America)"),
    ("pt", "Portuguese"),
    ("br", "Portuguese (Brazil)"),
    ("br-nodeadkeys", "Portuguese (Brazil, no dead keys)"),
    ("it", "Italian"),
    ("mt", "Maltese"),
    ("dk", "Danish"),
    ("no", "Norwegian"),
    ("se", "Swedish"),
    ("fi", "Finnish"),
    ("is", "Icelandic"),
    ("fo", "Faroese"),
    ("ee", "Estonian"),
    ("lv", "Latvian"),
    ("lt", "Lithuanian"),
    ("pl", "Polish"),
    ("cz", "Czech"),
    ("cz-qwerty", "Czech (QWERTY)"),
    ("sk", "Slovak"),
    ("sk-qwerty", "Slovak (QWERTY)"),
    ("hu", "Hungarian"),
    ("ro", "Romanian"),
    ("md", "Moldavian"),
    ("bg", "Bulgarian"),
    ("bg-phonetic", "Bulgarian (phonetic)"),
    ("gr", "Greek"),
    ("tr", "Turkish"),
    ("tr-f", "Turkish (F)"),
    ("si", "Slovenian"),
    ("hr", "Croatian"),
    ("ba", "Bosnian"),
    ("rs", "Serbian"),
    ("rs-latin", "Serbian (Latin)"),
    ("me", "Montenegrin"),
    ("mk", "Macedonian"),
    ("al", "Albanian"),
    ("ru", "Russian"),
    ("ru-phonetic", "Russian (phonetic)"),
    ("ua", "Ukrainian"),
    ("by", "Belarusian"),
    ("ge", "Georgian"),
    ("am", "Armenian"),
    ("az", "Azerbaijani"),
    ("kz", "Kazakh"),
    ("kg", "Kyrgyz"),
    ("uz", "Uzbek"),
    ("tj", "Tajik"),
    ("tm", "Turkmen"),
    ("mn", "Mongolian"),
    ("il", "Hebrew"),
    ("ara", "Arabic"),
    ("ara-azerty", "Arabic (AZERTY)"),
    ("ma", "Arabic (Morocco)"),
    ("dz", "Berber (Algeria)"),
    ("eg", "Arabic (Egypt)"),
    ("iq", "Iraqi"),
    ("sy", "Arabic (Syria)"),
    ("ir", "Persian"),
    ("af", "Dari"),
    ("pk", "Urdu (Pakistan)"),
    ("in", "Indian"),
    ("in-eng", "English (India)"),
    ("bd", "Bangla"),
    ("lk", "Sinhala"),
    ("np", "Nepali"),
    ("th", "Thai"),
    ("la", "Lao"),
    ("kh", "Khmer"),
    ("mm", "Burmese"),
    ("vn", "Vietnamese"),
    ("id", "Indonesian"),
    ("my", "Malay"),
    ("ph", "Filipino"),
    ("jp", "Japanese"),
    ("kr", "Korean"),
    ("cn", "Chinese"),
    ("tw", "Taiwanese"),
    ("ng", "English (Nigeria)"),
    ("ke", "Swahili (Kenya)"),
    ("et", "Amharic"),
    ("epo", "Esperanto"),
];

/// System languages as (locale, name).
pub const LANGUAGES: &[(&str, &str)] = &[
    ("en_US.UTF-8", "English (United States)"),
    ("en_GB.UTF-8", "English (United Kingdom)"),
    ("en_CA.UTF-8", "English (Canada)"),
    ("en_AU.UTF-8", "English (Australia)"),
    ("en_NZ.UTF-8", "English (New Zealand)"),
    ("en_IE.UTF-8", "English (Ireland)"),
    ("en_ZA.UTF-8", "English (South Africa)"),
    ("en_IN.UTF-8", "English (India)"),
    ("fr_FR.UTF-8", "French (France)"),
    ("fr_BE.UTF-8", "French (Belgium)"),
    ("fr_CA.UTF-8", "French (Canada)"),
    ("fr_CH.UTF-8", "French (Switzerland)"),
    ("fr_LU.UTF-8", "French (Luxembourg)"),
    ("de_DE.UTF-8", "German (Germany)"),
    ("de_AT.UTF-8", "German (Austria)"),
    ("de_CH.UTF-8", "German (Switzerland)"),
    ("es_ES.UTF-8", "Spanish (Spain)"),
    ("es_MX.UTF-8", "Spanish (Mexico)"),
    ("es_AR.UTF-8", "Spanish (Argentina)"),
    ("es_CO.UTF-8", "Spanish (Colombia)"),
    ("es_CL.UTF-8", "Spanish (Chile)"),
    ("es_US.UTF-8", "Spanish (United States)"),
    ("ca_ES.UTF-8", "Catalan"),
    ("eu_ES.UTF-8", "Basque"),
    ("gl_ES.UTF-8", "Galician"),
    ("it_IT.UTF-8", "Italian (Italy)"),
    ("it_CH.UTF-8", "Italian (Switzerland)"),
    ("pt_PT.UTF-8", "Portuguese (Portugal)"),
    ("pt_BR.UTF-8", "Portuguese (Brazil)"),
    ("nl_NL.UTF-8", "Dutch (Netherlands)"),
    ("nl_BE.UTF-8", "Dutch (Belgium)"),
    ("da_DK.UTF-8", "Danish"),
    ("nb_NO.UTF-8", "Norwegian Bokmal"),
    ("nn_NO.UTF-8", "Norwegian Nynorsk"),
    ("sv_SE.UTF-8", "Swedish"),
    ("fi_FI.UTF-8", "Finnish"),
    ("is_IS.UTF-8", "Icelandic"),
    ("ga_IE.UTF-8", "Irish"),
    ("cy_GB.UTF-8", "Welsh"),
    ("et_EE.UTF-8", "Estonian"),
    ("lv_LV.UTF-8", "Latvian"),
    ("lt_LT.UTF-8", "Lithuanian"),
    ("pl_PL.UTF-8", "Polish"),
    ("cs_CZ.UTF-8", "Czech"),
    ("sk_SK.UTF-8", "Slovak"),
    ("hu_HU.UTF-8", "Hungarian"),
    ("ro_RO.UTF-8", "Romanian"),
    ("bg_BG.UTF-8", "Bulgarian"),
    ("el_GR.UTF-8", "Greek"),
    ("tr_TR.UTF-8", "Turkish"),
    ("sl_SI.UTF-8", "Slovenian"),
    ("hr_HR.UTF-8", "Croatian"),
    ("bs_BA.UTF-8", "Bosnian"),
    ("sr_RS.UTF-8", "Serbian"),
    ("mk_MK.UTF-8", "Macedonian"),
    ("sq_AL.UTF-8", "Albanian"),
    ("ru_RU.UTF-8", "Russian"),
    ("uk_UA.UTF-8", "Ukrainian"),
    ("be_BY.UTF-8", "Belarusian"),
    ("ka_GE.UTF-8", "Georgian"),
    ("hy_AM.UTF-8", "Armenian"),
    ("az_AZ.UTF-8", "Azerbaijani"),
    ("kk_KZ.UTF-8", "Kazakh"),
    ("uz_UZ.UTF-8", "Uzbek"),
    ("he_IL.UTF-8", "Hebrew"),
    ("ar_SA.UTF-8", "Arabic (Saudi Arabia)"),
    ("ar_EG.UTF-8", "Arabic (Egypt)"),
    ("ar_MA.UTF-8", "Arabic (Morocco)"),
    ("ar_DZ.UTF-8", "Arabic (Algeria)"),
    ("ar_TN.UTF-8", "Arabic (Tunisia)"),
    ("fa_IR.UTF-8", "Persian"),
    ("ur_PK.UTF-8", "Urdu"),
    ("hi_IN.UTF-8", "Hindi"),
    ("bn_BD.UTF-8", "Bangla"),
    ("ta_IN.UTF-8", "Tamil"),
    ("te_IN.UTF-8", "Telugu"),
    ("mr_IN.UTF-8", "Marathi"),
    ("ne_NP.UTF-8", "Nepali"),
    ("si_LK.UTF-8", "Sinhala"),
    ("th_TH.UTF-8", "Thai"),
    ("vi_VN.UTF-8", "Vietnamese"),
    ("id_ID.UTF-8", "Indonesian"),
    ("ms_MY.UTF-8", "Malay"),
    ("fil_PH.UTF-8", "Filipino"),
    ("km_KH.UTF-8", "Khmer"),
    ("ja_JP.UTF-8", "Japanese"),
    ("ko_KR.UTF-8", "Korean"),
    ("zh_CN.UTF-8", "Chinese (Simplified)"),
    ("zh_TW.UTF-8", "Chinese (Traditional, Taiwan)"),
    ("zh_HK.UTF-8", "Chinese (Traditional, Hong Kong)"),
    ("af_ZA.UTF-8", "Afrikaans"),
    ("sw_KE.UTF-8", "Swahili"),
    ("am_ET.UTF-8", "Amharic"),
    ("eo.UTF-8", "Esperanto"),
];

/// Apply a layout to the installer's own console, best effort.
pub fn load_keymap(code: &str) {
    let console = match code {
        "gb" => "uk",
        "ch" => "de_CH-latin1",
        "ch-fr" => "fr_CH-latin1",
        "ca" => "cf",
        "latam" => "la-latin1",
        "br" => "br-abnt2",
        "us-intl" => "us-acentos",
        "us-dvorak" => "dvorak",
        "us-colemak" => "colemak",
        other => other,
    };
    let _ = Command::new("loadkeys").arg(console).output();
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockDev {
    pub path: String,
    pub size: u64,
    pub model: String,
    pub fstype: String,
    pub is_disk: bool,
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u < 3 {
        format!("{v:.0} {}", UNITS[u])
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// True when this device or one of its partitions holds the running live
/// system (mounted at /iso): that is the USB stick Celestia booted from.
fn holds_live_system(node: &Value) -> bool {
    let here = node["mountpoints"].as_array().map(|m| m.iter().any(|p| p.as_str() == Some("/iso"))).unwrap_or(false)
        || node["mountpoint"].as_str() == Some("/iso");
    here || node["children"].as_array().map(|c| c.iter().any(holds_live_system)).unwrap_or(false)
}

/// Parse `lsblk -J -b -o PATH,SIZE,TYPE,MODEL,FSTYPE,RO,MOUNTPOINTS` into
/// whole disks and partitions an installation can use. Skipped: loop
/// devices, optical and floppy drives, RAM disks, read-only and empty
/// devices, and the stick the live system runs from.
pub fn parse_lsblk(text: &str) -> Vec<BlockDev> {
    fn walk(node: &Value, out: &mut Vec<BlockDev>) {
        if holds_live_system(node) && node["type"].as_str() == Some("disk") {
            return;
        }
        let kind = node["type"].as_str().unwrap_or("");
        let path = node["path"].as_str().unwrap_or("");
        let size = node["size"].as_u64().or_else(|| node["size"].as_str()?.parse().ok()).unwrap_or(0);
        let read_only = node["ro"].as_bool().unwrap_or(false) || node["ro"].as_str() == Some("1");
        let skipped = ["/dev/zram", "/dev/ram", "/dev/fd", "/dev/sr"].iter().any(|p| path.starts_with(p));
        if (kind == "disk" || kind == "part") && !skipped && !read_only && size > 0 {
            out.push(BlockDev {
                path: path.into(),
                size,
                model: node["model"].as_str().unwrap_or("").trim().into(),
                fstype: node["fstype"].as_str().unwrap_or("").into(),
                is_disk: kind == "disk",
            });
        }
        if let Some(children) = node["children"].as_array() {
            for c in children {
                walk(c, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        if let Some(devs) = v["blockdevices"].as_array() {
            for d in devs {
                walk(d, &mut out);
            }
        }
    }
    out
}

const SAMPLE_LSBLK: &str = r#"{"blockdevices":[
 {"path":"/dev/nvme0n1","size":512110190592,"type":"disk","model":"Sample NVMe SSD","fstype":null,"children":[
  {"path":"/dev/nvme0n1p1","size":1073741824,"type":"part","model":null,"fstype":"vfat"},
  {"path":"/dev/nvme0n1p2","size":8589934592,"type":"part","model":null,"fstype":"swap"},
  {"path":"/dev/nvme0n1p3","size":502446514176,"type":"part","model":null,"fstype":"ext4"}]},
 {"path":"/dev/sda","size":1000204886016,"type":"disk","model":"Sample HDD","fstype":null}]}"#;

/// Disks and partitions of this machine. In a dry run on a machine where
/// none can be listed, a sample set is shown so every screen can be tried.
pub fn block_devices(dry_run: bool) -> Vec<BlockDev> {
    let real = output("lsblk", &["-J", "-b", "-o", "PATH,SIZE,TYPE,MODEL,FSTYPE,RO,MOUNTPOINTS"])
        .map(|s| parse_lsblk(&s))
        .unwrap_or_default();
    if real.is_empty() && dry_run {
        parse_lsblk(SAMPLE_LSBLK)
    } else {
        real
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_and_language_lists_are_large_and_unique() {
        for list in [KEYMAPS, LANGUAGES] {
            let mut codes: Vec<&str> = list.iter().map(|e| e.0).collect();
            let n = codes.len();
            codes.sort();
            codes.dedup();
            assert_eq!(codes.len(), n, "duplicate code");
        }
        assert!(KEYMAPS.len() >= 100 && LANGUAGES.len() >= 90);
        assert!(LANGUAGES.iter().all(|l| l.0.ends_with(".UTF-8")));
        assert!(LANGUAGES.contains(&("fr_FR.UTF-8", "French (France)")));
    }

    #[test]
    fn lsblk_is_parsed_into_disks_and_partitions() {
        let devs = parse_lsblk(SAMPLE_LSBLK);
        assert_eq!(devs.len(), 5);
        assert!(devs[0].is_disk && devs[0].path == "/dev/nvme0n1" && devs[0].model == "Sample NVMe SSD");
        assert!(!devs[1].is_disk && devs[1].fstype == "vfat");
    }

    #[test]
    fn lsblk_skips_loop_rom_and_zram() {
        let text = r#"{"blockdevices":[
            {"path":"/dev/loop0","size":"100","type":"loop"},
            {"path":"/dev/sr0","size":"100","type":"rom"},
            {"path":"/dev/zram0","size":"100","type":"disk"},
            {"path":"/dev/vda","size":"2048","type":"disk"}]}"#;
        let devs = parse_lsblk(text);
        assert_eq!(devs.len(), 1);
        assert_eq!((devs[0].path.as_str(), devs[0].size), ("/dev/vda", 2048));
    }

    #[test]
    fn lsblk_skips_floppy_empty_readonly_and_the_live_stick() {
        let text = r#"{"blockdevices":[
            {"path":"/dev/fd0","size":4096,"type":"disk","ro":false},
            {"path":"/dev/sdc","size":0,"type":"disk","ro":false},
            {"path":"/dev/sdd","size":4096,"type":"disk","ro":true},
            {"path":"/dev/sdb","size":16000000000,"type":"disk","ro":false,"mountpoints":[null],"children":[
              {"path":"/dev/sdb1","size":1500000000,"type":"part","ro":false,"mountpoints":["/iso"]}]},
            {"path":"/dev/vda","size":42949672960,"type":"disk","ro":false,"mountpoints":[null]}]}"#;
        let devs = parse_lsblk(text);
        let paths: Vec<&str> = devs.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, ["/dev/vda"]);
    }

    #[test]
    fn garbage_lsblk_gives_no_devices() {
        assert!(parse_lsblk("not json").is_empty());
    }

    #[test]
    fn timezone_list_is_complete_and_clean() {
        let z = timezones();
        assert!(z.len() > 300, "only {} zones", z.len());
        for name in ["UTC", "Europe/Paris", "America/Argentina/Buenos_Aires", "Asia/Kolkata", "Pacific/Auckland"] {
            assert!(z.contains(&name.to_string()), "{name} missing");
        }
        assert!(!z.iter().any(|n| n.starts_with("posix") || n.ends_with(".tab")));
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(512110190592), "476.9 GB");
        assert_eq!(human_size(1000204886016), "931.5 GB");
    }

    #[test]
    fn wifi_lines_are_parsed_and_deduplicated() {
        let w = parse_wifi("Home:82:WPA2\nHome:40:WPA2\nCafe\\:Guest:55:\n:30:WPA2\n");
        assert_eq!(w.len(), 2);
        assert_eq!(w[0], Wifi { ssid: "Home".into(), signal: "82".into(), security: "WPA2".into() });
        assert_eq!(w[1].ssid, "Cafe:Guest");
        assert_eq!(w[1].security, "");
    }
}
