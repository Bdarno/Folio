//! Zero-async LAN wireless transfer server and native e-ink QR code renderer.
//!
//! Starts an embedded single-threaded HTTP server on the local Wi-Fi network so users
//! can scan a QR code on their phone and upload books, fonts, or wallpapers
//! directly into `folio/{books,fonts,wallpapers}/`.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use qrcode::{Color, QrCode};
use serde::{Deserialize, Serialize};

use crate::canvas::GrayCanvas;
use crate::screensaver::StandbyCard;
use crate::storage::{
    AppState, StandbyMode, default_shared_wallpaper_dirs, discover_wallpapers_with_shared,
};

mod companion;
mod files;
use companion::Companion;
pub(crate) use companion::Jump;

pub const DEFAULT_TRANSFER_PORT: u16 = 8088;
pub const MAX_UPLOAD_BYTES: u64 = 128 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const UPLOAD_CHUNK_BYTES: usize = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadKind {
    Book,
    Font,
    Wallpaper,
    Dict,
}

impl UploadKind {
    pub fn badge(self) -> &'static str {
        self.badge_for(crate::storage::UiLang::Zh)
    }

    pub fn badge_for(self, lang: crate::storage::UiLang) -> &'static str {
        match self {
            Self::Book => crate::storage::tr(lang, "书籍", "Book"),
            Self::Font => crate::storage::tr(lang, "字体", "Font"),
            Self::Wallpaper => crate::storage::tr(lang, "壁纸", "Wallpaper"),
            Self::Dict => crate::storage::tr(lang, "词典", "Dict"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Book => "book",
            Self::Font => "font",
            Self::Wallpaper => "wallpaper",
            Self::Dict => "dict",
        }
    }

    pub fn subdir(self) -> &'static str {
        match self {
            Self::Book => "books",
            Self::Font => "fonts",
            Self::Wallpaper => "wallpapers",
            Self::Dict => "dicts",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedFile {
    pub name: String,
    pub kind: UploadKind,
    pub bytes: u64,
}

#[derive(Serialize)]
struct BooksApiResponse {
    ui_lang: String,
    books: Vec<BookEntryJson>,
    recent: Vec<RecentEntryJson>,
    wallpapers: Vec<String>,
    standby_mode: String,
    active_wallpaper: Option<String>,
    standby_quote: String,
    standby_source: String,
}

#[derive(Deserialize)]
struct StandbyUpdatePayload {
    mode: Option<String>,
    wallpaper: Option<String>,
    quote: Option<String>,
    source: Option<String>,
    date_day: Option<String>,
    date_month: Option<String>,
    weekday: Option<String>,
}

#[derive(Serialize)]
struct BookEntryJson {
    name: String,
    bytes: u64,
}

#[derive(Serialize)]
struct RecentEntryJson {
    name: String,
    kind: &'static str,
    badge: &'static str,
    bytes: u64,
}

#[derive(Serialize)]
struct UploadOkResponse<'a> {
    ok: bool,
    name: &'a str,
    kind: &'a str,
    badge: &'a str,
    bytes: u64,
}

#[derive(Serialize)]
struct ErrorResponse<'a> {
    ok: bool,
    error: &'a str,
}

/// Rank candidate IPv4 addresses, filtering out loopback, link-local, CGNAT, and
/// proxy Fake-IP TUN ranges (`198.18.0.0/15`), preferring `192.168.x.x` LAN addresses.
pub fn pick_best_lan_ip(candidates: &[Ipv4Addr]) -> String {
    let mut best: Option<(u8, Ipv4Addr)> = None;
    for &ip in candidates {
        let o = ip.octets();
        let priority = if ip.is_loopback()
            || ip.is_unspecified()
            || ip.is_link_local()
            || ip.is_multicast()
            || ip.is_broadcast()
            || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
            || (o[0] == 100 && (o[1] & 0xC0) == 64)
        {
            0
        } else if o[0] == 192 && o[1] == 168 {
            3
        } else if o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) {
            2
        } else {
            1
        };
        if priority > 0 && best.is_none_or(|(bp, _)| priority > bp) {
            best = Some((priority, ip));
        }
    }
    best.map(|(_, ip)| ip.to_string())
        .unwrap_or_else(|| "127.0.0.1".to_string())
}

/// Live Wi-Fi connection diagnostics used by the wireless companion view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiStatus {
    pub enabled: Option<bool>,
    pub connected: bool,
    pub ssid: Option<String>,
    pub ip: Option<String>,
}

/// Parse an IPv4 address from `ip -4 addr show wlan0` or BusyBox `ifconfig wlan0` output.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_wlan_ipv4(output: &str) -> Option<Ipv4Addr> {
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("inet addr:") {
            let ip_str = rest.split_whitespace().next()?;
            if let Ok(ip) = ip_str.parse::<Ipv4Addr>() {
                return Some(ip);
            }
        } else if let Some(rest) = trimmed.strip_prefix("inet ") {
            let token = rest.split_whitespace().next()?;
            let ip_str = token.split('/').next()?;
            if let Ok(ip) = ip_str.parse::<Ipv4Addr>() {
                return Some(ip);
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn run_cmd_stdout(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(target_os = "linux")]
fn detect_wlan0_ip_linux() -> Option<Ipv4Addr> {
    for (cmd, args) in [
        ("ip", &["-4", "addr", "show", "wlan0"][..]),
        ("ifconfig", &["wlan0"][..]),
    ] {
        if let Some(out) = run_cmd_stdout(cmd, args)
            && let Some(ip) = parse_wlan_ipv4(&out)
            && !ip.is_loopback()
            && !ip.is_link_local()
        {
            return Some(ip);
        }
    }
    None
}

/// Detect the preferred LAN IPv4 address using non-transmitting UDP route probes
/// (falling back to `wlan0` interface inspection on Linux). Honors `FOLIO_LAN_IP`.
pub fn detect_lan_ip() -> String {
    if let Ok(explicit) = std::env::var("FOLIO_LAN_IP") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let targets = [
        "192.168.1.1:80",
        "192.168.0.1:80",
        "192.168.31.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
        "1.1.1.1:80",
        "8.8.8.8:80",
    ];
    let mut candidates = Vec::new();
    for target in targets {
        let probe = UdpSocket::bind("0.0.0.0:0").and_then(|sock| {
            sock.connect(target)?;
            sock.local_addr()
        });
        if let Ok(addr) = probe
            && let std::net::IpAddr::V4(v4) = addr.ip()
            && !candidates.contains(&v4)
        {
            candidates.push(v4);
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(wlan_ip) = detect_wlan0_ip_linux()
        && !candidates.contains(&wlan_ip)
    {
        candidates.push(wlan_ip);
    }
    pick_best_lan_ip(&candidates)
}

/// Probe current Wi-Fi radio state, association status, SSID, and LAN IP.
pub fn probe_wifi_status() -> WifiStatus {
    let ip_str = detect_lan_ip();
    let lan_ip = (ip_str != "127.0.0.1").then_some(ip_str);

    #[cfg(target_os = "linux")]
    {
        let enabled = run_cmd_stdout("lipc-get-prop", &["com.lab126.wifid", "enable"])
            .map(|v| v.trim() == "1");
        let cm_connected = run_cmd_stdout("lipc-get-prop", &["com.lab126.wifid", "cmState"])
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("CONNECTED"));
        let ssid = run_cmd_stdout("iwgetid", &["-r"]).or_else(|| {
            run_cmd_stdout("lipc-get-prop", &["com.lab126.wifid", "currentEssid"])
                .filter(|s| !s.is_empty())
        });
        WifiStatus {
            enabled,
            connected: lan_ip.is_some() || cm_connected,
            ssid,
            ip: lan_ip,
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        let connected = lan_ip.is_some();
        WifiStatus {
            enabled: Some(connected),
            connected,
            ssid: None,
            ip: lan_ip,
        }
    }
}

/// Enable or disable Kindle Wi-Fi radio via `lipc-set-prop`.
/// Returns `true` if the toggle command succeeded.
pub fn set_wifi_enabled(enable: bool) -> bool {
    #[cfg(target_os = "linux")]
    {
        let val = if enable { "1" } else { "0" };
        let ok = std::process::Command::new("lipc-set-prop")
            .args(["com.lab126.wifid", "enable", val])
            .status()
            .is_ok_and(|s| s.success());
        if ok && enable {
            let _ = std::process::Command::new("lipc-set-prop")
                .args(["com.lab126.wifid", "ensureConnection", "1"])
                .status();
        }
        ok
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = enable;
        false
    }
}

/// Discovered or saved Wi-Fi network entry for the built-in Wi-Fi Manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal_dbm: i32,
    pub secured: bool,
    pub saved: bool,
    pub connected: bool,
    pub network_id: Option<u32>,
}

/// Decode `wpa_supplicant` `\xNN` UTF-8 escapes and `\\` / `\"` sequences in SSIDs.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn decode_wpa_ssid(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'x' | b'X' if i + 3 < bytes.len() => {
                    if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 2]), hex_val(bytes[i + 3])) {
                        out.push((hi << 4) | lo);
                        i += 4;
                        continue;
                    }
                }
                b'\\' => {
                    out.push(b'\\');
                    i += 2;
                    continue;
                }
                b'"' => {
                    out.push(b'"');
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).trim().to_string()
}

/// Parse `wpa_cli -i wlan0 scan_results` output, keeping the strongest signal per SSID.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_wpa_scan_results(output: &str) -> Vec<WifiNetwork> {
    let mut by_ssid: std::collections::HashMap<String, WifiNetwork> =
        std::collections::HashMap::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("bssid") || trimmed.starts_with("Selected") {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 5 {
            continue;
        }
        let signal_dbm = cols[2].trim().parse::<i32>().unwrap_or(-90);
        let flags = cols[3].to_ascii_uppercase();
        let secured = flags.contains("WPA") || flags.contains("WEP") || flags.contains("RSN");
        let ssid = decode_wpa_ssid(cols[4..].join("\t").trim());
        if ssid.is_empty() {
            continue;
        }
        by_ssid
            .entry(ssid.clone())
            .and_modify(|existing| {
                if signal_dbm > existing.signal_dbm {
                    existing.signal_dbm = signal_dbm;
                    existing.secured = secured;
                }
            })
            .or_insert(WifiNetwork {
                ssid,
                signal_dbm,
                secured,
                saved: false,
                connected: false,
                network_id: None,
            });
    }
    let mut list: Vec<WifiNetwork> = by_ssid.into_values().collect();
    list.sort_by(|a, b| {
        b.signal_dbm
            .cmp(&a.signal_dbm)
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    list
}

/// Parse `wpa_cli -i wlan0 list_networks` output into `(id, decoded_ssid, is_current)`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_wpa_list_networks(output: &str) -> Vec<(u32, String, bool)> {
    let mut out = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("network id")
            || trimmed.starts_with("Selected")
        {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 2 {
            continue;
        }
        let Ok(id) = cols[0].trim().parse::<u32>() else {
            continue;
        };
        let ssid = decode_wpa_ssid(cols[1].trim());
        if ssid.is_empty() {
            continue;
        }
        let flags = cols.get(3).copied().unwrap_or("");
        let is_current = flags.to_ascii_uppercase().contains("CURRENT");
        out.push((id, ssid, is_current));
    }
    out
}

/// Merge scan results and saved `wpa_supplicant` networks, sorting connected > saved > signal.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn merge_wifi_networks(
    mut scanned: Vec<WifiNetwork>,
    saved: Vec<(u32, String, bool)>,
    current_ssid: Option<&str>,
) -> Vec<WifiNetwork> {
    for (id, ssid, is_current) in saved {
        let active = is_current || current_ssid.is_some_and(|c| c == ssid);
        if let Some(entry) = scanned.iter_mut().find(|n| n.ssid == ssid) {
            entry.saved = true;
            entry.network_id = Some(id);
            entry.connected = active;
        } else {
            scanned.push(WifiNetwork {
                ssid,
                signal_dbm: -100,
                secured: true,
                saved: true,
                connected: active,
                network_id: Some(id),
            });
        }
    }
    if let Some(cur) = current_ssid.filter(|s| !s.is_empty())
        && let Some(entry) = scanned.iter_mut().find(|n| n.ssid == cur)
    {
        entry.connected = true;
    }
    scanned.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.saved.cmp(&a.saved))
            .then_with(|| b.signal_dbm.cmp(&a.signal_dbm))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    scanned
}

/// Scan nearby Wi-Fi networks and merge with saved Kindle `wpa_supplicant` profiles.
pub fn scan_wifi_networks() -> Vec<WifiNetwork> {
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("wpa_cli")
            .args(["-i", "wlan0", "scan"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        std::thread::sleep(std::time::Duration::from_millis(450));
        let scan_out =
            run_cmd_stdout("wpa_cli", &["-i", "wlan0", "scan_results"]).unwrap_or_default();
        let list_out =
            run_cmd_stdout("wpa_cli", &["-i", "wlan0", "list_networks"]).unwrap_or_default();
        let status = probe_wifi_status();
        merge_wifi_networks(
            parse_wpa_scan_results(&scan_out),
            parse_wpa_list_networks(&list_out),
            status.ssid.as_deref(),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "linux")]
fn wpa_quote_value(s: &str) -> String {
    let cleaned: String = s.chars().filter(|c| !c.is_control()).collect();
    let escaped = cleaned.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Connect to a saved or new Wi-Fi network via `wpa_cli`.
pub fn connect_wifi_network(
    ssid: &str,
    password: Option<&str>,
    existing_id: Option<u32>,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let _ = set_wifi_enabled(true);
        if let Some(id) = existing_id
            && password.is_none()
        {
            let id_s = id.to_string();
            let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "enable_network", &id_s]);
            let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "select_network", &id_s]);
            let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "reassociate"]);
            let _ = std::process::Command::new("lipc-set-prop")
                .args(["com.lab126.wifid", "ensureConnection", "1"])
                .status();
            return Ok(());
        }
        let id_str = if let Some(id) = existing_id {
            id.to_string()
        } else {
            run_cmd_stdout("wpa_cli", &["-i", "wlan0", "add_network"])
                .and_then(|s| s.lines().last().map(|l| l.trim().to_string()))
                .filter(|s| s.parse::<u32>().is_ok())
                .ok_or_else(|| "wpa_cli add_network failed".to_string())?
        };
        let q_ssid = wpa_quote_value(ssid);
        let ok_ssid = run_cmd_stdout(
            "wpa_cli",
            &["-i", "wlan0", "set_network", &id_str, "ssid", &q_ssid],
        )
        .is_some_and(|r| r.contains("OK"));
        if !ok_ssid {
            return Err("failed to set SSID".to_string());
        }
        let ok_auth = if let Some(pw) = password.filter(|p| !p.is_empty()) {
            let q_pw = wpa_quote_value(pw);
            run_cmd_stdout(
                "wpa_cli",
                &["-i", "wlan0", "set_network", &id_str, "psk", &q_pw],
            )
            .is_some_and(|r| r.contains("OK"))
        } else {
            run_cmd_stdout(
                "wpa_cli",
                &["-i", "wlan0", "set_network", &id_str, "key_mgmt", "NONE"],
            )
            .is_some_and(|r| r.contains("OK"))
        };
        if !ok_auth {
            let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "remove_network", &id_str]);
            return Err("failed to set Wi-Fi password".to_string());
        }
        let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "enable_network", &id_str]);
        let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "select_network", &id_str]);
        let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "save_config"]);
        let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "reassociate"]);
        let _ = std::process::Command::new("lipc-set-prop")
            .args(["com.lab126.wifid", "ensureConnection", "1"])
            .status();
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ssid, password, existing_id);
        Err("Wi-Fi connection requires Kindle Linux".to_string())
    }
}

/// Remove a saved Wi-Fi profile from `wpa_supplicant`.
pub fn forget_wifi_network(network_id: u32) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let id_s = network_id.to_string();
        let ok = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "remove_network", &id_s])
            .is_some_and(|r| r.contains("OK"));
        let _ = run_cmd_stdout("wpa_cli", &["-i", "wlan0", "save_config"]);
        if ok {
            Ok(())
        } else {
            Err("failed to forget network".to_string())
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = network_id;
        Err("Wi-Fi management requires Kindle Linux".to_string())
    }
}

/// Percent-decode a UTF-8 query/path value.
fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Validate, sanitize, and classify an uploaded filename into books/fonts/wallpapers.
///
/// Rejects path traversal (`..`, `/`, `\`), control characters, hidden/empty names,
/// and unsupported extensions.
pub fn classify_and_sanitize(raw_name: &str) -> Option<(UploadKind, String)> {
    let decoded = percent_decode(raw_name)?;
    let trimmed = decoded.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_control() || c == ':')
    {
        return None;
    }

    let path = Path::new(trimmed);
    let stem = path.file_stem()?.to_str()?;
    if stem.is_empty() || stem.starts_with('.') {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let kind = if lower.ends_with(".fb2.zip") {
        UploadKind::Book
    } else if lower.ends_with(".dict.dz") || lower.ends_with(".idx.gz") {
        UploadKind::Dict
    } else {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "epub" | "pdf" | "cbz" | "fb2" | "mobi" | "azw3" | "azw" | "txt" | "md"
            | "markdown" | "html" | "htm" => UploadKind::Book,
            "ttf" | "otf" | "ttc" => UploadKind::Font,
            "png" | "jpg" | "jpeg" => UploadKind::Wallpaper,
            "ifo" | "idx" | "dict" | "dz" => UploadKind::Dict,
            _ => return None,
        }
    };

    Some((kind, trimmed.to_string()))
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub struct TransferServer {
    jumps: mpsc::Receiver<Jump>,
    port: u16,
    url: String,
    stop_flag: Arc<AtomicBool>,
    received: Arc<Mutex<Vec<ReceivedFile>>>,
    change_count: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl TransferServer {
    pub fn start(
        base_dir: PathBuf,
        preferred_port: u16,
        book: Arc<crate::book::Book>,
        live: bool,
    ) -> io::Result<Self> {
        let (tx, jumps) = mpsc::sync_channel(1);
        let companion = Companion {
            book,
            jumps: live.then_some(tx),
        };
        let listener = TcpListener::bind(("0.0.0.0", preferred_port))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let ip = detect_lan_ip();
        let url = format!("http://{ip}:{port}");

        let _ = fs::create_dir_all(base_dir.join("books"));
        let _ = fs::create_dir_all(base_dir.join("fonts"));
        let _ = fs::create_dir_all(base_dir.join("wallpapers"));
        let _ = fs::create_dir_all(base_dir.join("dicts"));
        let _ = fs::create_dir_all(base_dir.join("logs"));

        let stop_flag = Arc::new(AtomicBool::new(false));
        let received = Arc::new(Mutex::new(Vec::new()));
        let change_count = Arc::new(AtomicUsize::new(0));

        let thread_stop = Arc::clone(&stop_flag);
        let thread_received = Arc::clone(&received);
        let thread_changes = Arc::clone(&change_count);
        let thread = thread::Builder::new()
            .name("folio-transfer".to_string())
            .spawn(move || {
                run_accept_loop(
                    listener,
                    base_dir,
                    thread_stop,
                    thread_received,
                    thread_changes,
                    companion,
                );
            })?;

        Ok(Self {
            jumps,
            port,
            url,
            stop_flag,
            received,
            change_count,
            thread: Some(thread),
        })
    }

    #[allow(dead_code)]
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn received(&self) -> Vec<ReceivedFile> {
        self.received.lock().map(|g| g.clone()).unwrap_or_default()
    }

    #[allow(dead_code)]
    pub fn received_count(&self) -> usize {
        self.received.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn take_jump(&self) -> Option<Jump> {
        self.jumps.try_recv().ok()
    }

    pub fn change_count(&self) -> usize {
        self.change_count.load(Ordering::SeqCst)
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for TransferServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_accept_loop(
    listener: TcpListener,
    base_dir: PathBuf,
    stop_flag: Arc<AtomicBool>,
    received: Arc<Mutex<Vec<ReceivedFile>>>,
    change_count: Arc<AtomicUsize>,
    companion: Companion,
) {
    while !stop_flag.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _addr)) => {
                let _ = handle_connection(stream, &base_dir, &received, &change_count, &companion);
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

struct ParsedRequest {
    method: String,
    target: String,
    cross_origin: bool,
    content_length: Option<u64>,
    body_prefix: Vec<u8>,
}

fn read_http_head(stream: &mut TcpStream) -> io::Result<Option<ParsedRequest>> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP header too large",
            ));
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(None),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(e),
        }
    };

    let head_bytes = &buf[..header_end];
    let body_prefix = buf[header_end + 4..].to_vec();
    let head_str = String::from_utf8_lossy(head_bytes);
    let mut lines = head_str.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("").to_string();
    if method.is_empty() || target.is_empty() {
        return Ok(None);
    }

    let mut content_length = None;
    let mut host = "";
    let mut origin = None;
    for line in lines {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if key.eq_ignore_ascii_case("content-length") {
            content_length = value.parse().ok();
        } else if key.eq_ignore_ascii_case("host") {
            host = value;
        } else if key.eq_ignore_ascii_case("origin") {
            origin = Some(value);
        }
    }
    let cross_origin = origin.is_some_and(|url| {
        !url.strip_prefix("http://")
            .is_some_and(|name| name.eq_ignore_ascii_case(host))
    });
    Ok(Some(ParsedRequest {
        method,
        target,
        cross_origin,
        content_length,
        body_prefix,
    }))
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn split_target(target: &str) -> (&str, Option<&str>) {
    match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    }
}

fn query_param<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    let q = query?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(v);
        }
    }
    None
}

fn handle_connection(
    mut stream: TcpStream,
    base_dir: &Path,
    received: &Arc<Mutex<Vec<ReceivedFile>>>,
    change_count: &Arc<AtomicUsize>,
    companion: &Companion,
) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;

    let Some(req) = read_http_head(&mut stream)? else {
        return Ok(());
    };
    if req.cross_origin && matches!(req.method.as_str(), "POST" | "DELETE") {
        return write_response(
            &mut stream,
            "403 Forbidden",
            "application/json; charset=utf-8",
            json_error("请从本机无线伴侣页面提交操作").as_bytes(),
        );
    }
    let (path, query) = split_target(&req.target);

    match (req.method.as_str(), path) {
        ("GET", "/") | ("GET", "/index.html") => {
            write_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                UPLOAD_PAGE_HTML.as_bytes(),
            )?;
        }
        (
            _,
            "/api/search"
            | "/api/dict"
            | "/api/jump"
            | "/api/config"
            | "/api/highlights"
            | "/api/highlights/note"
            | "/api/highlights/delete",
        ) => {
            companion.handle(&mut stream, &req, base_dir, change_count)?;
        }
        ("GET", "/api/files") => {
            files::handle_list_files(&mut stream, base_dir, query)?;
        }
        ("GET", "/api/files/download") => {
            files::handle_download_file(&mut stream, base_dir, query)?;
        }
        ("POST", "/api/files/rename") => {
            files::handle_rename_file(&mut stream, base_dir, change_count, &req)?;
        }
        ("POST", "/api/files/delete") => {
            files::handle_delete_file(&mut stream, base_dir, change_count, &req)?;
        }
        ("GET", "/api/books") => {
            let body = build_books_json(base_dir, received);
            write_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                body.as_bytes(),
            )?;
        }
        ("DELETE", "/api/books") | ("POST", "/api/books/delete") => {
            handle_delete_book(&mut stream, base_dir, change_count, query)?;
        }
        ("POST", "/api/standby") => {
            handle_standby_update(&mut stream, base_dir, change_count, &req)?;
        }
        ("GET", "/api/highlights.md") => {
            let state = AppState::load(&base_dir.join("state.json"));
            let md = state.export_highlights_markdown();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/markdown; charset=utf-8\r\nContent-Disposition: attachment; filename=\"folio_highlights.md\"\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                md.len()
            );
            stream.write_all(header.as_bytes())?;
            stream.write_all(md.as_bytes())?;
            stream.flush()?;
        }
        ("POST", "/upload") => {
            handle_upload(&mut stream, base_dir, received, change_count, query, &req)?;
        }
        ("OPTIONS", "/upload")
        | ("OPTIONS", "/api/standby")
        | ("OPTIONS", "/api/books")
        | ("OPTIONS", "/api/files")
        | ("OPTIONS", "/api/files/rename")
        | ("OPTIONS", "/api/files/delete") => {
            let resp = "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
            stream.write_all(resp.as_bytes())?;
            stream.flush()?;
        }
        _ => {
            let err = json_error("未找到页面");
            write_response(
                &mut stream,
                "404 Not Found",
                "application/json; charset=utf-8",
                err.as_bytes(),
            )?;
        }
    }

    Ok(())
}

fn handle_delete_book(
    stream: &mut TcpStream,
    base_dir: &Path,
    change_count: &Arc<AtomicUsize>,
    query: Option<&str>,
) -> io::Result<()> {
    let Some(raw_name) = query_param(query, "name") else {
        let err = json_error("缺少文件名参数 name");
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    };
    let Some((UploadKind::Book, safe_name)) = classify_and_sanitize(raw_name) else {
        let err = json_error("非法书名或不支持的格式");
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    };
    let path = base_dir.join("books").join(&safe_name);
    if !path.is_file() {
        let err = json_error("文件不存在");
        return write_response(
            stream,
            "404 Not Found",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    }
    let state_path = base_dir.join("state.json");
    let mut state = AppState::load_checked(&state_path)?;
    if let Err(e) = fs::remove_file(&path) {
        let msg = format!("删除失败: {e}");
        let err = json_error(&msg);
        return write_response(
            stream,
            "500 Internal Server Error",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    }
    state.forget_progress(&path.to_string_lossy());
    state.save(&state_path)?;
    change_count.fetch_add(1, Ordering::SeqCst);
    write_response(
        stream,
        "200 OK",
        "application/json; charset=utf-8",
        br#"{"ok":true}"#,
    )
}

fn read_small_body(
    stream: &mut TcpStream,
    req: &ParsedRequest,
    max_bytes: u64,
) -> io::Result<Vec<u8>> {
    let content_length = req.content_length.unwrap_or(req.body_prefix.len() as u64);
    if content_length > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "request body too large",
        ));
    }
    let target_len = content_length as usize;
    let mut body = Vec::with_capacity(target_len);
    let prefix_take = req.body_prefix.len().min(target_len);
    body.extend_from_slice(&req.body_prefix[..prefix_take]);
    let mut buf = [0u8; 2048];
    while body.len() < target_len {
        let to_read = (target_len - body.len()).min(buf.len());
        let n = stream.read(&mut buf[..to_read])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated HTTP request",
            ));
        }
        body.extend_from_slice(&buf[..n]);
    }
    Ok(body)
}

fn handle_standby_update(
    stream: &mut TcpStream,
    base_dir: &Path,
    change_count: &Arc<AtomicUsize>,
    req: &ParsedRequest,
) -> io::Result<()> {
    let body = match read_small_body(stream, req, 16 * 1024) {
        Ok(b) => b,
        Err(e) => {
            let err = json_error(&format!("请求体无效: {e}"));
            return write_response(
                stream,
                "400 Bad Request",
                "application/json; charset=utf-8",
                err.as_bytes(),
            );
        }
    };
    let payload: StandbyUpdatePayload = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => {
            let err = json_error(&format!("JSON 格式错误: {e}"));
            return write_response(
                stream,
                "400 Bad Request",
                "application/json; charset=utf-8",
                err.as_bytes(),
            );
        }
    };

    let state_path = base_dir.join("state.json");
    let mut state = AppState::load_checked(&state_path)?;
    if let Some(mode_str) = &payload.mode
        && let Some(mode) = StandbyMode::from_str_opt(mode_str)
    {
        state.standby_mode = mode;
    }
    if let Some(wp) = &payload.wallpaper {
        let trimmed = wp.trim();
        if trimmed.is_empty() {
            state.active_wallpaper = None;
        } else if let Some((UploadKind::Wallpaper, safe_name)) = classify_and_sanitize(trimmed) {
            state.active_wallpaper = Some(safe_name);
        }
    }
    state.save(&state_path)?;

    if let Some(quote) = payload.quote {
        let trimmed_q = quote.trim();
        if !trimmed_q.is_empty() {
            let standby_path = base_dir.join("standby.json");
            let mut card = StandbyCard::from_json_file(&standby_path)
                .unwrap_or_else(|_| StandbyCard::default_for_reading(None, None));
            card.quote = trimmed_q.to_string();
            if let Some(src) = payload.source {
                let s = src.trim();
                if !s.is_empty() {
                    card.source = s.to_string();
                }
            }
            if let Some(day) = payload.date_day {
                let s = day.trim();
                if !s.is_empty() {
                    card.date_day = s.to_string();
                }
            }
            if let Some(month) = payload.date_month {
                let s = month.trim();
                if !s.is_empty() {
                    card.date_month = s.to_string();
                }
            }
            if let Some(wd) = payload.weekday {
                let s = wd.trim();
                if !s.is_empty() {
                    card.weekday = s.to_string();
                }
            }
            let _ = card.save_json_file(&standby_path);
        }
    }

    change_count.fetch_add(1, Ordering::SeqCst);
    write_response(
        stream,
        "200 OK",
        "application/json; charset=utf-8",
        br#"{"ok":true}"#,
    )
}

fn handle_upload(
    stream: &mut TcpStream,
    base_dir: &Path,
    received: &Arc<Mutex<Vec<ReceivedFile>>>,
    change_count: &Arc<AtomicUsize>,
    query: Option<&str>,
    req: &ParsedRequest,
) -> io::Result<()> {
    let Some(raw_name) = query_param(query, "name") else {
        let err = json_error("缺少文件名参数 name");
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    };

    let Some((kind, safe_name)) = classify_and_sanitize(raw_name) else {
        let err = json_error("不支持的文件类型或非法文件名");
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    };

    let Some(content_length) = req.content_length else {
        let err = json_error("缺少 Content-Length 请求头");
        return write_response(
            stream,
            "411 Length Required",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    };

    if content_length > MAX_UPLOAD_BYTES {
        let err = json_error("文件超过 128 MB 上限");
        return write_response(
            stream,
            "413 Payload Too Large",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    }

    let target_dir = if kind == UploadKind::Wallpaper
        && query_param(query, "area").is_some_and(|a| a.eq_ignore_ascii_case("sleepwall"))
        && let Some(shared) = files::FileArea::Sleepwall.dir(base_dir)
        && shared.is_dir()
    {
        shared
    } else {
        base_dir.join(kind.subdir())
    };
    if let Err(e) = fs::create_dir_all(&target_dir) {
        let msg = format!("创建目录失败: {e}");
        let err = json_error(&msg);
        return write_response(
            stream,
            "500 Internal Server Error",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    }

    let final_path = target_dir.join(&safe_name);
    let part_path = target_dir.join(format!("{safe_name}.part"));

    let write_res = stream_body_to_file(stream, &part_path, content_length, &req.body_prefix);
    if let Err(e) = write_res {
        let _ = fs::remove_file(&part_path);
        let msg = format!("写入文件失败: {e}");
        let err = json_error(&msg);
        return write_response(
            stream,
            "400 Bad Request",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    }

    if let Err(e) = fs::rename(&part_path, &final_path) {
        let _ = fs::remove_file(&part_path);
        let msg = format!("保存文件失败: {e}");
        let err = json_error(&msg);
        return write_response(
            stream,
            "500 Internal Server Error",
            "application/json; charset=utf-8",
            err.as_bytes(),
        );
    }

    if let Ok(mut guard) = received.lock() {
        guard.push(ReceivedFile {
            name: safe_name.clone(),
            kind,
            bytes: content_length,
        });
    }
    change_count.fetch_add(1, Ordering::SeqCst);

    let ok_json = serde_json::to_string(&UploadOkResponse {
        ok: true,
        name: &safe_name,
        kind: kind.key(),
        badge: kind.badge(),
        bytes: content_length,
    })
    .unwrap_or_else(|_| "{\"ok\":true}".to_string());

    write_response(
        stream,
        "200 OK",
        "application/json; charset=utf-8",
        ok_json.as_bytes(),
    )
}

fn stream_body_to_file(
    stream: &mut TcpStream,
    part_path: &Path,
    content_length: u64,
    body_prefix: &[u8],
) -> io::Result<()> {
    let mut file = File::create(part_path)?;
    let mut remaining = content_length;

    let prefix_take = (body_prefix.len() as u64).min(remaining) as usize;
    if prefix_take > 0 {
        file.write_all(&body_prefix[..prefix_take])?;
        remaining -= prefix_take as u64;
    }

    let mut buf = vec![0u8; UPLOAD_CHUNK_BYTES];
    while remaining > 0 {
        let to_read = (buf.len() as u64).min(remaining) as usize;
        let n = stream.read(&mut buf[..to_read])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF during upload",
            ));
        }
        file.write_all(&buf[..n])?;
        remaining -= n as u64;
    }

    file.sync_all()?;
    Ok(())
}

fn build_books_json(base_dir: &Path, received: &Arc<Mutex<Vec<ReceivedFile>>>) -> String {
    let books_dir = base_dir.join("books");
    let mut books = Vec::new();
    if let Ok(entries) = fs::read_dir(&books_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !crate::storage::is_supported_book_path(&path) {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                books.push(BookEntryJson {
                    name: name.to_string(),
                    bytes,
                });
            }
        }
    }
    books.sort_by(|a, b| a.name.cmp(&b.name));

    let recent = received
        .lock()
        .map(|list| {
            list.iter()
                .rev()
                .take(10)
                .map(|r| RecentEntryJson {
                    name: r.name.clone(),
                    kind: r.kind.key(),
                    badge: r.kind.badge(),
                    bytes: r.bytes,
                })
                .collect()
        })
        .unwrap_or_default();

    let shared_wps = default_shared_wallpaper_dirs();
    let wp_refs: Vec<&Path> = shared_wps.iter().map(PathBuf::as_path).collect();
    let wallpapers: Vec<String> =
        discover_wallpapers_with_shared(&base_dir.join("wallpapers"), &wp_refs)
            .into_iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
            .collect();
    let state = AppState::load(&base_dir.join("state.json"));
    let card = StandbyCard::from_json_file(&base_dir.join("standby.json"))
        .unwrap_or_else(|_| StandbyCard::default_for_reading(None, None));

    serde_json::to_string(&BooksApiResponse {
        ui_lang: match state.ui_lang {
            crate::storage::UiLang::Zh => "zh",
            crate::storage::UiLang::En => "en",
        }
        .to_string(),
        books,
        recent,
        wallpapers,
        standby_mode: state.standby_mode.as_str().to_string(),
        active_wallpaper: state.active_wallpaper,
        standby_quote: card.quote,
        standby_source: card.source,
    })
    .unwrap_or_else(|_| "{\"books\":[],\"recent\":[],\"wallpapers\":[]}".to_string())
}

fn json_error(msg: &str) -> String {
    serde_json::to_string(&ErrorResponse {
        ok: false,
        error: msg,
    })
    .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"error\"}".to_string())
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

/// Render a high-contrast pure-black/white QR code centered at `center_x`, starting at `top_y`.
///
/// Includes a standard 4-module pure-white quiet zone and integer pixel module scaling so the
/// code scans effortlessly off a 300 ppi e-ink panel. Returns total rendered height in pixels.
pub fn draw_qr_code(
    canvas: &mut GrayCanvas,
    data: &str,
    center_x: usize,
    top_y: usize,
    max_size: usize,
) -> Option<usize> {
    let code = QrCode::new(data.as_bytes()).ok()?;
    let quiet = 4usize;
    let modules = code.width();
    let total_modules = modules + quiet * 2;
    let module_px = max_size / total_modules;
    if module_px == 0 {
        return None;
    }

    let qr_px = total_modules * module_px;
    let origin_x = center_x.saturating_sub(qr_px / 2);

    canvas.fill_rect(origin_x, top_y, qr_px, qr_px, 0xFF);
    canvas.draw_rect_outline(origin_x, top_y, qr_px, qr_px, 1, 0xCC);

    let colors = code.to_colors();
    for row in 0..modules {
        for col in 0..modules {
            if colors[row * modules + col] == Color::Dark {
                let px = origin_x + (col + quiet) * module_px;
                let py = top_y + (row + quiet) * module_px;
                canvas.fill_rect(px, py, module_px, module_px, 0x00);
            }
        }
    }

    Some(qr_px)
}

const UPLOAD_PAGE_HTML: &str = include_str!("transfer/companion.html");

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::env;

    #[test]
    fn parse_wlan_ipv4_handles_ip_and_ifconfig_outputs() {
        let ip_out = "3: wlan0: <BROADCAST,MULTICAST,UP,LOWER_UP>\n    inet 192.168.31.42/24 brd 192.168.31.255 scope global wlan0\n";
        assert_eq!(
            parse_wlan_ipv4(ip_out),
            Some(Ipv4Addr::new(192, 168, 31, 42))
        );

        let ifconfig_out = "wlan0     Link encap:Ethernet  HWaddr AA:BB:CC:DD:EE:FF\n          inet addr:10.0.0.17  Bcast:10.0.0.255  Mask:255.255.255.0\n";
        assert_eq!(
            parse_wlan_ipv4(ifconfig_out),
            Some(Ipv4Addr::new(10, 0, 0, 17))
        );

        assert_eq!(parse_wlan_ipv4("wlan0: DOWN\n"), None);
    }

    #[test]
    fn pick_best_lan_ip_filters_proxy_tun_and_prefers_private_lan() {
        assert_eq!(
            pick_best_lan_ip(&[
                Ipv4Addr::new(198, 18, 0, 1),
                Ipv4Addr::new(127, 0, 0, 1),
                Ipv4Addr::new(10, 0, 0, 12),
                Ipv4Addr::new(192, 168, 31, 88),
            ]),
            "192.168.31.88"
        );
        assert_eq!(
            pick_best_lan_ip(&[Ipv4Addr::new(198, 18, 0, 1), Ipv4Addr::new(100, 64, 0, 5),]),
            "127.0.0.1"
        );
    }

    #[test]
    fn classify_and_sanitize_routes_and_blocks_bad_names() {
        assert_eq!(
            classify_and_sanitize("%E4%B8%89%E4%BD%93.epub"),
            Some((UploadKind::Book, "三体.epub".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("notes.MD"),
            Some((UploadKind::Book, "notes.MD".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("novel.fb2"),
            Some((UploadKind::Book, "novel.fb2".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("novel.fb2.zip"),
            Some((UploadKind::Book, "novel.fb2.zip".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("小说.PDF"),
            Some((UploadKind::Book, "小说.PDF".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("kindle.mobi"),
            Some((UploadKind::Book, "kindle.mobi".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("kindle.azw3"),
            Some((UploadKind::Book, "kindle.azw3".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("manga.cbz"),
            Some((UploadKind::Book, "manga.cbz".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("LXGWWenKai.ttf"),
            Some((UploadKind::Font, "LXGWWenKai.ttf".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("cover.JPG"),
            Some((UploadKind::Wallpaper, "cover.JPG".to_string()))
        );
        assert_eq!(
            classify_and_sanitize("oxford.idx.gz"),
            Some((UploadKind::Dict, "oxford.idx.gz".to_string()))
        );
        assert_eq!(classify_and_sanitize("archive.tar.gz"), None);
        assert_eq!(classify_and_sanitize("../a.epub"), None);
        assert_eq!(classify_and_sanitize("%2e%2e/a.epub"), None);
        assert_eq!(classify_and_sanitize("dir\\a.txt"), None);
        assert_eq!(classify_and_sanitize("malware.exe"), None);
        assert_eq!(classify_and_sanitize(".epub"), None);
        assert_eq!(classify_and_sanitize(""), None);
        assert_eq!(classify_and_sanitize("a\nb.txt"), None);
    }

    #[test]
    fn http_server_serves_page_accepts_upload_and_rejects_bad_ext() {
        let dir = env::temp_dir().join(format!(
            "folio_transfer_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let mut server =
            TransferServer::start(dir.clone(), 0, Arc::new(crate::book::Book::demo()), false)
                .expect("server should start");
        let port = server.port();

        // 1. GET /
        let get_resp = send_raw_http(port, b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let get_text = String::from_utf8_lossy(&get_resp);
        assert!(get_text.starts_with("HTTP/1.1 200 OK"));
        assert!(get_text.contains("Folio · 素笺"));

        // 2. POST /upload Chinese TXT
        let body = "第一章 素笺\n正文内容。".as_bytes();
        let req = format!(
            "POST /upload?name=%E4%B8%89%E4%BD%93.txt HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut raw = req.into_bytes();
        raw.extend_from_slice(body);
        let up_resp = send_raw_http(port, &raw);
        let up_text = String::from_utf8_lossy(&up_resp);
        assert!(up_text.starts_with("HTTP/1.1 200 OK"), "resp={up_text}");
        assert!(up_text.contains("\"ok\":true"));

        let saved_path = dir.join("books").join("三体.txt");
        assert_eq!(fs::read(&saved_path).unwrap(), body);
        let rec = server.received();
        assert_eq!(rec.len(), 1);
        assert_eq!(rec[0].name, "三体.txt");
        assert_eq!(rec[0].kind, UploadKind::Book);
        assert_eq!(rec[0].bytes, body.len() as u64);

        // 3. GET /api/books lists uploaded book
        let api_resp = send_raw_http(port, b"GET /api/books HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let api_text = String::from_utf8_lossy(&api_resp);
        assert!(api_text.starts_with("HTTP/1.1 200 OK"));
        assert!(api_text.contains("三体.txt"));

        // 3b. GET /api/highlights.md exports Markdown
        let md_resp = send_raw_http(
            port,
            b"GET /api/highlights.md HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        let md_text = String::from_utf8_lossy(&md_resp);
        assert!(md_text.starts_with("HTTP/1.1 200 OK"), "resp={md_text}");
        assert!(md_text.contains("text/markdown"));
        assert!(md_text.contains("Folio · 素笺 书摘"));

        // 4. Reject .exe upload with 400
        let bad_req = b"POST /upload?name=evil.exe HTTP/1.1\r\nHost: localhost\r\nContent-Length: 3\r\n\r\nabc";
        let bad_resp = send_raw_http(port, bad_req);
        let bad_text = String::from_utf8_lossy(&bad_resp);
        assert!(
            bad_text.starts_with("HTTP/1.1 400 Bad Request"),
            "resp={bad_text}"
        );

        // 5. POST /api/standby updates state.json & standby.json and increments change_count
        let standby_body = r#"{"mode":"cover","quote":"静水流深。","source":"素笺"}"#.as_bytes();
        let standby_req = format!(
            "POST /api/standby HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
            standby_body.len()
        );
        let mut standby_raw = standby_req.into_bytes();
        standby_raw.extend_from_slice(standby_body);
        let sb_resp = send_raw_http(port, &standby_raw);
        assert!(String::from_utf8_lossy(&sb_resp).starts_with("HTTP/1.1 200 OK"));
        let st = AppState::load(&dir.join("state.json"));
        assert_eq!(st.standby_mode, StandbyMode::Cover);
        let card = StandbyCard::from_json_file(&dir.join("standby.json")).unwrap();
        assert_eq!(card.quote, "静水流深。");
        assert!(server.change_count() >= 2);

        // 6. DELETE /api/books rejects traversal and deletes uploaded book
        let del_bad = send_raw_http(
            port,
            b"DELETE /api/books?name=../evil.txt HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert!(String::from_utf8_lossy(&del_bad).starts_with("HTTP/1.1 400 Bad Request"));
        let del_ok = send_raw_http(
            port,
            b"DELETE /api/books?name=%E4%B8%89%E4%BD%93.txt HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert!(String::from_utf8_lossy(&del_ok).starts_with("HTTP/1.1 200 OK"));
        assert!(!saved_path.exists());

        server.stop();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn draw_qr_code_renders_quiet_zone_and_dark_modules() {
        let mut canvas = GrayCanvas::with_size(500, 500, 0xEE);
        let h = draw_qr_code(&mut canvas, "http://192.168.1.42:8088", 250, 40, 420)
            .expect("qr should render");
        assert!(h > 100 && h <= 420);

        let left = 250 - h / 2;
        // Corner inside quiet zone must be pure white (0xFF) just inside border.
        assert_eq!(canvas.get_pixel(left + 2, 40 + 2), Some(0xFF));

        let mut dark_count = 0usize;
        let mut white_count = 0usize;
        for y in 40..40 + h {
            for x in left..left + h {
                match canvas.get_pixel(x, y) {
                    Some(0x00) => dark_count += 1,
                    Some(0xFF) => white_count += 1,
                    _ => {}
                }
            }
        }
        assert!(dark_count > 100);
        assert!(white_count > dark_count);
    }

    pub(crate) fn request(
        port: u16,
        target: &str,
        body: Option<&str>,
        expected: u16,
    ) -> serde_json::Value {
        let method = if body.is_some() { "POST" } else { "GET" };
        let payload = body.unwrap_or("");
        let raw = format!(
            "{method} {target} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        );
        let bytes = send_raw_http(port, raw.as_bytes());
        let response = String::from_utf8(bytes).unwrap();
        assert!(
            response.starts_with(&format!("HTTP/1.1 {expected} ")),
            "{response}"
        );
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    #[test]
    fn companion_validates_queries_settings_and_jump_requests() {
        let dir = env::temp_dir().join(format!("folio_api_search_{}", std::process::id()));
        let book = Arc::new(crate::book::Book::demo());
        let mut server = TransferServer::start(dir.clone(), 0, book, true).unwrap();
        let port = server.port();
        let foreign = send_raw_http(port, b"POST /api/config HTTP/1.1\r\nHost: localhost\r\nOrigin: http://other.example\r\nContent-Length: 2\r\n\r\n{}");
        assert!(foreign.starts_with(b"HTTP/1.1 403"));
        for q in ["", "%20", "%FF", "%0A", "a&q=b", &"a".repeat(65)] {
            request(port, &format!("/api/search?q={q}"), None, 400);
        }
        request(port, "/api/search", None, 400);
        let found = request(port, "/api/search?q=%E7%A7%8B%E5%A4%9C", None, 200);
        assert_eq!(found["book_title"], "素笺 · 试读样章");
        let hit = &found["hits"][0];
        assert_eq!(hit["chapter_index"], 0);
        assert_eq!(hit["block_index"], 1);
        assert!(hit["snippet"].as_str().unwrap().contains("秋夜"));
        for body in [
            r#"{"chapter_index":99}"#,
            r#"{"chapter_index":1,"block_index":999}"#,
            "{}",
        ] {
            request(port, "/api/jump", Some(body), 400);
        }
        assert!(server.take_jump().is_none());
        let jump = r#"{"chapter_index":0,"block_index":1}"#;
        request(port, "/api/jump", Some(jump), 200);
        request(port, "/api/jump", Some(jump), 409);
        assert_eq!(
            server.take_jump(),
            Some(Jump {
                chapter_index: 0,
                block_index: Some(1)
            })
        );
        assert!(server.take_jump().is_none());
        for body in [
            r#"{"preset":"other"}"#,
            r#"{"font_size_delta":13}"#,
            r#"{"left_handed":true,"full_refresh_every":1}"#,
            r#"{"line_spacing_delta":-6}"#,
            r#"{"page_margin":"tiny"}"#,
            r#"{"progress":{}}"#,
        ] {
            request(port, "/api/config", Some(body), 400);
        }
        assert_eq!(server.change_count(), 0);
        assert_eq!(
            request(port, "/api/config", None, 200)["left_handed"],
            false
        );
        assert_eq!(
            request(port, "/api/config", None, 200)["haptic_enabled"],
            true
        );
        assert_eq!(
            request(port, "/api/config", None, 200)["partial_waveform"],
            "reagl"
        );
        request(
            port,
            "/api/config",
            Some(r#"{"haptic_enabled":false,"partial_waveform":"gl16"}"#),
            200,
        );
        assert_eq!(
            request(port, "/api/config", None, 200)["haptic_enabled"],
            false
        );
        assert_eq!(
            request(port, "/api/config", None, 200)["partial_waveform"],
            "gl16"
        );
        request(
            port,
            "/api/config",
            Some(r#"{"partial_waveform":"bad"}"#),
            400,
        );
        request(
            port,
            "/api/config",
            Some(
                r#"{"page_turn_anim":"slide","tap_zone_mode":"onehand","edge_brightness":false,"footer_mode":"minibar","auto_crop_margins":false}"#,
            ),
            200,
        );
        let cfg = request(port, "/api/config", None, 200);
        assert_eq!(cfg["page_turn_anim"], "slide");
        assert_eq!(cfg["tap_zone_mode"], "onehand");
        assert_eq!(cfg["edge_brightness"], false);
        assert_eq!(cfg["footer_mode"], "minibar");
        assert_eq!(cfg["auto_crop_margins"], false);
        request(
            port,
            "/api/config",
            Some(r#"{"tap_zone_mode":"bogus"}"#),
            400,
        );
        server.stop();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_highlights_can_be_annotated_exported_and_deleted_without_stale_edits() {
        let dir = env::temp_dir().join(format!("folio_api_notes_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        fs::write(&path,r#"{"highlights":[{"book_title":"山海集","chapter_title":"序","excerpt":"风起。","created_at":8}]}"#).unwrap();
        let state = AppState::load(&path);
        assert_eq!(state.highlights[0].note, None);
        assert!(!state.export_highlights_markdown().contains("批注"));
        let mut server =
            TransferServer::start(dir.clone(), 0, Arc::new(crate::book::Book::demo()), false)
                .unwrap();
        let port = server.port();
        request(port, "/api/jump", Some(r#"{"chapter_index":0}"#), 409);
        let data = request(port, "/api/highlights", None, 200);
        assert_eq!(data["highlights"][0]["excerpt"], "风起。");
        request(
            port,
            "/api/highlights/note",
            Some(&format!(
                r#"{{"index":0,"revision":0,"note":"{}"}}"#,
                "注".repeat(501)
            )),
            400,
        );
        request(
            port,
            "/api/highlights/note",
            Some(r#"{"index":0,"revision":0,"note":" 初读\n记下这一句 "}"#),
            200,
        );
        let md = AppState::load(&path).export_highlights_markdown();
        assert!(md.contains("> 风起。\n\n**批注**\n\n> 初读\n> 记下这一句"));
        request(
            port,
            "/api/highlights/delete",
            Some(r#"{"index":0,"revision":0}"#),
            409,
        );
        request(
            port,
            "/api/highlights/delete",
            Some(r#"{"index":0,"revision":1}"#),
            200,
        );
        assert!(AppState::load(&path).highlights.is_empty());
        fs::write(&path, b"broken").unwrap();
        request(port, "/api/config", Some(r#"{"left_handed":true}"#), 500);
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        server.stop();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_manager_lists_downloads_renames_migrating_progress_and_guards_readonly_areas() {
        let dir = env::temp_dir().join(format!(
            "folio_file_mgr_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let books_dir = dir.join("books");
        let ro_docs = dir.join("documents");
        let shared_wp = dir.join("sleepwall");
        fs::create_dir_all(&books_dir).unwrap();
        fs::create_dir_all(&ro_docs).unwrap();
        fs::create_dir_all(&shared_wp).unwrap();
        fs::write(ro_docs.join("stock.txt"), "原厂书内容").unwrap();
        let state_path = dir.join("state.json");
        let mut state = AppState::default();
        let old_id = books_dir.join("old.txt").display().to_string();
        state.record_progress(&old_id, 2, 3, 10, 5);
        state.save(&state_path).unwrap();
        fs::write(books_dir.join("old.txt"), "本地书正文").unwrap();

        let area_docs = files::FileArea::Documents;
        assert!(!area_docs.writable());
        assert_eq!(
            files::sanitize_area_filename(files::FileArea::Logs, "probe.log"),
            Some("probe.log".to_string())
        );
        assert_eq!(
            files::sanitize_area_filename(files::FileArea::Logs, "../probe.log"),
            None
        );
        assert_eq!(
            files::sanitize_area_filename(files::FileArea::Books, "probe.log"),
            None
        );

        let mut server =
            TransferServer::start(dir.clone(), 0, Arc::new(crate::book::Book::demo()), false)
                .unwrap();
        let port = server.port();

        // List books returns old.txt.
        let listed = request(port, "/api/files?area=books", None, 200);
        assert_eq!(listed["area"], "books");
        assert_eq!(listed["entries"][0]["name"], "old.txt");

        // Download streams exact bytes and attachment header.
        let dl = send_raw_http(
            port,
            b"GET /api/files/download?area=books&name=old.txt HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        let dl_str = String::from_utf8_lossy(&dl);
        assert!(dl_str.starts_with("HTTP/1.1 200 OK"));
        assert!(dl_str.contains("Content-Disposition: attachment; filename*=UTF-8''old.txt"));
        assert!(dl_str.ends_with("本地书正文"));

        // Rename book migrates progress and last_book.
        request(
            port,
            "/api/files/rename",
            Some(r#"{"area":"books","old_name":"old.txt","new_name":"new.txt"}"#),
            200,
        );
        let new_id = books_dir.join("new.txt").display().to_string();
        let reloaded = AppState::load(&state_path);
        assert_eq!(reloaded.last_book.as_deref(), Some(new_id.as_str()));
        assert!(reloaded.progress.contains_key(&new_id));
        assert!(!reloaded.progress.contains_key(&old_id));

        // Reject extension mismatch and traversal.
        request(
            port,
            "/api/files/rename",
            Some(r#"{"area":"books","old_name":"new.txt","new_name":"bad.exe"}"#),
            400,
        );
        request(
            port,
            "/api/files/delete",
            Some(r#"{"area":"documents","name":"stock.txt"}"#),
            403,
        );

        // Delete writable book works and forgets progress.
        request(
            port,
            "/api/files/delete",
            Some(r#"{"area":"books","name":"new.txt"}"#),
            200,
        );
        assert!(!books_dir.join("new.txt").exists());
        assert!(!AppState::load(&state_path).progress.contains_key(&new_id));

        server.stop();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wpa_wifi_parsers_decode_utf8_dedup_and_sort() {
        assert_eq!(decode_wpa_ssid(r"\xe4\xb9\xa6\xe6\x88\xbf"), "书房");
        assert_eq!(decode_wpa_ssid(r#"Bob\"s\\WiFi"#), r#"Bob"s\WiFi"#);

        let scan = "bssid / frequency / signal level / flags / ssid\n\
            aa:bb:cc:dd:ee:01\t2412\t-68\t[WPA2-PSK-CCMP][ESS]\tHomeNet\n\
            aa:bb:cc:dd:ee:02\t5180\t-45\t[WPA2-PSK-CCMP][ESS]\tHomeNet\n\
            aa:bb:cc:dd:ee:03\t2437\t-72\t[ESS]\tCafeFree\n\
            aa:bb:cc:dd:ee:04\t2462\t-55\t[WPA2-PSK-CCMP][ESS]\t\\xe4\\xb9\\xa6\\xe6\\x88\\xbf\n\
            aa:bb:cc:dd:ee:05\t2412\t-40\t[ESS]\t\n";
        let scanned = parse_wpa_scan_results(scan);
        assert_eq!(scanned.len(), 3);
        assert_eq!(scanned[0].ssid, "HomeNet");
        assert_eq!(scanned[0].signal_dbm, -45);
        assert!(scanned[0].secured);
        assert_eq!(scanned[1].ssid, "书房");
        assert_eq!(scanned[2].ssid, "CafeFree");
        assert!(!scanned[2].secured);

        let list = "network id / ssid / bssid / flags\n\
            0\t\\xe4\\xb9\\xa6\\xe6\\x88\\xbf\tany\t[CURRENT]\n\
            1\tOffice5G\tany\t[DISABLED]\n";
        let saved = parse_wpa_list_networks(list);
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0], (0, "书房".to_string(), true));

        let merged = merge_wifi_networks(scanned, saved, Some("书房"));
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].ssid, "书房");
        assert!(merged[0].connected && merged[0].saved);
        assert_eq!(merged[0].network_id, Some(0));
        assert_eq!(merged[1].ssid, "Office5G");
        assert!(merged[1].saved && !merged[1].connected);
        assert_eq!(merged[2].ssid, "HomeNet");
        assert_eq!(merged[3].ssid, "CafeFree");
    }

    fn send_raw_http(port: u16, req: &[u8]) -> Vec<u8> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect should succeed");
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
        stream.write_all(req).expect("write should succeed");
        stream.flush().ok();
        let mut out = Vec::new();
        stream.read_to_end(&mut out).expect("read should succeed");
        out
    }
}
