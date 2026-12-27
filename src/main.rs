use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn ratl_bin() -> String {
    if let Ok(v) = std::env::var("RATL") {
        return v;
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let local = PathBuf::from(home).join(".local/bin/ratl");
    if local.exists() {
        return local.to_string_lossy().into_owned();
    }
    "ratl".into()
}

fn theme() -> Value {
    json!({
        "preset":"forest","foreground":"#dce9df","background":"#10120f","label":"#96a58a","muted":"#8c9484",
        "border":"#6aa84f","title":"#6aa84f","accent":"#6aa84f","focus_foreground":"#10120f","focus_background":"#6aa84f",
        "input_foreground":"#dce9df","input_background":"#181a16","danger":"#d97583","error":"#d97583"
    })
}
fn symbols() -> Value {
    json!({"checkbox_checked":"●","checkbox_unchecked":"○","radio_selected":"●","radio_unselected":"○","radio_cursor":"›",
        "select_selected":"›","select_unselected":" ","slider_left":"","slider_right":"","slider_filled":"━","slider_empty":"─",
        "button_left":"","button_right":"","scroll_up":"↑","scroll_down":"↓","text_cursor":"▏","separator":"─"})
}

fn have(cmd: &str) -> bool {
    Command::new("sh")
        .arg("-lc")
        .arg(format!("command -v {} >/dev/null 2>&1", shell_escape(cmd)))
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
fn shell_escape(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn run_cmd(args: &[String], root: bool, input: Option<&str>) -> (i32, String) {
    let mut cmd = if root && unsafe { libc::geteuid() } != 0 {
        let mut c = Command::new("sudo");
        c.arg("--").args(args);
        c
    } else {
        let mut c = Command::new(&args[0]);
        c.args(&args[1..]);
        c
    };
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if input.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (127, format!("{}: {e}", args.join(" "))),
    };
    if let Some(text) = input
        && let Some(stdin) = child.stdin.as_mut()
    {
        let _ = stdin.write_all(text.as_bytes());
    }
    let out = match child.wait_with_output() {
        Ok(o) => o,
        Err(e) => return (127, e.to_string()),
    };
    let mut s = String::from_utf8_lossy(&out.stdout).to_string();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(1), s)
}

#[derive(Clone, Debug)]
struct Partition {
    num: Option<u32>,
    path: Option<String>,
    _name: String,
    start_mib: f64,
    end_mib: f64,
    size_bytes: u64,
    fs: String,
    label: String,
    flags: Vec<String>,
    mounted: Vec<String>,
    kind: String,
    partlabel: String,
}
#[derive(Clone, Debug)]
struct Disk {
    path: String,
    model: String,
    size_bytes: u64,
    transport: String,
    pttype: String,
    logical: u64,
    physical: u64,
    parts: Vec<Partition>,
}
#[derive(Clone, Debug)]
struct Op {
    kind: String,
    desc: String,
    device: String,
    details: Value,
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn free_piece(start_mib: f64, end_mib: f64) -> Partition {
    Partition {
        num: None,
        path: None,
        _name: "unallocated".into(),
        start_mib,
        end_mib,
        size_bytes: ((end_mib - start_mib) * 1024.0 * 1024.0).max(0.0) as u64,
        fs: String::new(),
        label: String::new(),
        flags: vec![],
        mounted: vec![],
        kind: "free".into(),
        partlabel: String::new(),
    }
}
fn human(bytes: u64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut u = 0usize;
    while v >= 1024.0 && u < units.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{} {}", bytes, units[u])
    } else {
        format!("{:.2} {}", v, units[u])
    }
}

fn parse_parted(device: &str) -> Result<Disk> {
    let (rc, out) = run_cmd(
        &[
            "parted".into(),
            "-sm".into(),
            device.into(),
            "unit".into(),
            "B".into(),
            "print".into(),
            "free".into(),
        ],
        true,
        None,
    );
    if rc != 0 {
        bail!("parted failed for {device}: {out}");
    }
    let mut disk = Disk {
        path: device.into(),
        model: String::new(),
        size_bytes: 0,
        transport: String::new(),
        pttype: String::new(),
        logical: 512,
        physical: 512,
        parts: vec![],
    };
    for raw in out.lines() {
        let line = raw.trim().trim_end_matches(';');
        if line.is_empty() {
            continue;
        }
        let f: Vec<String> = line.split(':').map(|s| s.to_string()).collect();
        if line.starts_with("/dev/") && f.len() >= 7 {
            disk.path = f[0].clone();
            disk.size_bytes = f[1].trim_end_matches('B').parse().unwrap_or(0);
            disk.transport = f[2].clone();
            disk.logical = f[3].trim_end_matches('B').parse().unwrap_or(512);
            disk.physical = f[4].trim_end_matches('B').parse().unwrap_or(512);
            disk.pttype = f[5].clone();
            disk.model = f[6].clone();
        } else if f.len() >= 5 && f[0].parse::<u32>().is_ok() {
            let num = f[0].parse::<u32>().ok();
            let start =
                f[1].trim_end_matches('B').parse::<f64>().unwrap_or(0.0) / (1024.0 * 1024.0);
            let end = f[2].trim_end_matches('B').parse::<f64>().unwrap_or(0.0) / (1024.0 * 1024.0);
            let size = f[3].trim_end_matches('B').parse::<u64>().unwrap_or(0);
            let fs = f[4].clone();
            let flags = f.get(6).cloned().unwrap_or_default();
            let part_path = part_path_for(&disk.path, num.unwrap_or(0));
            disk.parts.push(Partition {
                num,
                path: Some(part_path),
                _name: String::new(),
                start_mib: start,
                end_mib: end,
                size_bytes: size,
                fs,
                label: String::new(),
                flags: if flags.is_empty() {
                    vec![]
                } else {
                    flags
                        .split(',')
                        .map(|x| x.trim().to_string())
                        .filter(|x| !x.is_empty())
                        .collect()
                },
                mounted: vec![],
                kind: "partition".into(),
                partlabel: String::new(),
            });
        } else if f.len() >= 5 && f[4] == "free" {
            let start =
                f[1].trim_end_matches('B').parse::<f64>().unwrap_or(0.0) / (1024.0 * 1024.0);
            let end = f[2].trim_end_matches('B').parse::<f64>().unwrap_or(0.0) / (1024.0 * 1024.0);
            let size = f[3].trim_end_matches('B').parse::<u64>().unwrap_or(0);
            if size > 1024 * 1024 {
                disk.parts.push(Partition {
                    num: None,
                    path: None,
                    _name: "unallocated".into(),
                    start_mib: start,
                    end_mib: end,
                    size_bytes: size,
                    fs: String::new(),
                    label: String::new(),
                    flags: vec![],
                    mounted: vec![],
                    kind: "free".into(),
                    partlabel: String::new(),
                });
            }
        }
    }
    enrich_lsblk(&mut disk);
    disk.parts.sort_by(|a, b| {
        a.start_mib
            .partial_cmp(&b.start_mib)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(disk)
}

fn part_path_for(disk: &str, num: u32) -> String {
    let needs_p = disk
        .chars()
        .last()
        .map(|c| c.is_ascii_digit())
        .unwrap_or(false)
        && (disk.contains("/nvme") || disk.contains("/mmcblk") || disk.contains("/loop"));
    if needs_p {
        format!("{disk}p{num}")
    } else {
        format!("{disk}{num}")
    }
}

fn enrich_lsblk(disk: &mut Disk) {
    let (rc, out) = run_cmd(
        &[
            "lsblk".into(),
            "-Jbpo".into(),
            "NAME,PATH,TYPE,SIZE,FSTYPE,LABEL,PARTLABEL,MOUNTPOINTS,PKNAME,MODEL,TRAN,PTTYPE"
                .into(),
        ],
        false,
        None,
    );
    if rc != 0 {
        return;
    }
    let v: Value = serde_json::from_str(&out).unwrap_or(json!({}));
    let mut map: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    fn walk(node: &Value, map: &mut std::collections::HashMap<String, Value>) {
        if let Some(arr) = node.get("blockdevices").and_then(|x| x.as_array()) {
            for n in arr {
                if let Some(name) = n.get("name").and_then(|x| x.as_str()) {
                    map.insert(name.to_string(), n.clone());
                }
                walk(n, map);
            }
        }
        if let Some(arr) = node.get("children").and_then(|x| x.as_array()) {
            for n in arr {
                if let Some(name) = n.get("name").and_then(|x| x.as_str()) {
                    map.insert(name.to_string(), n.clone());
                }
                walk(n, map);
            }
        }
    }
    walk(&v, &mut map);
    for p in &mut disk.parts {
        if p.kind != "partition" {
            continue;
        }
        if let Some(path) = &p.path
            && let Some(info) = map.get(path)
        {
            p.fs = info
                .get("fstype")
                .and_then(|x| x.as_str())
                .unwrap_or(&p.fs)
                .to_string();
            p.label = info
                .get("label")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            p.partlabel = info
                .get("partlabel")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(m) = info.get("mountpoints").and_then(|x| x.as_array()) {
                p.mounted = m
                    .iter()
                    .filter_map(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect();
            }
        }
    }
}

fn ratl_run(mut dialog: Value) -> Option<Value> {
    if let Some(obj) = dialog.as_object_mut() {
        obj.entry("theme".to_string()).or_insert(theme());
        obj.entry("symbols".to_string()).or_insert(symbols());
        obj.entry("fullscreen".to_string()).or_insert(json!(false));
        obj.entry("gap".to_string()).or_insert(json!(0));
        obj.entry("padding".to_string()).or_insert(json!(0));
    }
    let json = serde_json::to_vec(&dialog).ok()?;
    let mut cmd = Command::new(ratl_bin());
    cmd.arg("--json")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = cmd.spawn().ok()?;
    child.stdin.take()?.write_all(&json).ok()?;
    let out = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        return None;
    }
    serde_json::from_str(&text).ok()
}

/// Declared id (or label fallback) of the button that finished the dialog.
fn outcome_button_id(r: &Value) -> String {
    r.get("button_id")
        .or_else(|| r.get("button"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// Action that finished the dialog, preferring ratl's explicit button_action.
fn outcome_action(r: &Value) -> String {
    r.get("button_action")
        .or_else(|| r.get("action"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// Value of a dropdown menu item, with a fallback for the legacy `__menu:` name.
fn outcome_menu_item(r: &Value) -> Option<String> {
    if let Some(item) = r.get("menu_item").and_then(|x| x.as_str()) {
        return Some(item.to_string());
    }
    let button = r.get("button").and_then(|x| x.as_str())?;
    let rest = button.strip_prefix("__menu:")?;
    rest.split_once(':').map(|(_, item)| item.to_owned())
}

fn outcome_submitted(r: &Value) -> bool {
    outcome_action(r) == "submit"
}

fn message_dialog(title: &str, text: &str, width: &str) -> Value {
    json!({"title":title,"width":width,"min_width":48,"max_width":120,"padding":0,
        "children":[{"type":"label","text":text}],
        "buttons":[{"id":"ok","label":"OK","action":"submit","kind":"primary"}]})
}
fn message(title: &str, text: &str, width: &str) {
    let _ = ratl_run(message_dialog(title, text, width));
}
fn confirm_dialog(title: &str, text: &str, ok_label: &str, danger: bool) -> Value {
    json!({"title":title,"width":"72%","min_width":52,"max_width":110,"padding":0,
        "children":[{"type":"label","text":text}],
        "buttons":[{"id":"cancel","label":"Cancel","action":"cancel"},{"id":"ok","label":ok_label,"action":"submit","kind": if danger {"danger"} else {"primary"}}]})
}
fn confirm(title: &str, text: &str, ok_label: &str, danger: bool) -> bool {
    let Some(r) = ratl_run(confirm_dialog(title, text, ok_label, danger)) else {
        return false;
    };
    outcome_submitted(&r) && outcome_button_id(&r) == "ok"
}

fn list_disks() -> Vec<Value> {
    let (rc, out) = run_cmd(
        &[
            "lsblk".into(),
            "-Jbpo".into(),
            "NAME,PATH,TYPE,SIZE,MODEL,TRAN,PTTYPE".into(),
        ],
        false,
        None,
    );
    if rc != 0 {
        return vec![];
    }
    let v: Value = serde_json::from_str(&out).unwrap_or(json!({}));
    let mut disks = vec![];
    fn walk(node: &Value, out: &mut Vec<Value>) {
        if let Some(arr) = node.get("blockdevices").and_then(|x| x.as_array()) {
            for n in arr {
                let name = n.get("name").and_then(|x| x.as_str()).unwrap_or("");
                if n.get("type").and_then(|x| x.as_str()) == Some("disk")
                    && !name.starts_with("zram")
                    && !name.starts_with("loop")
                    && !name.starts_with("ram")
                {
                    out.push(n.clone());
                }
                walk(n, out);
            }
        }
    }
    walk(&v, &mut disks);
    disks
}

fn disk_label(d: &Value) -> String {
    let path = d.get("path").and_then(|x| x.as_str()).unwrap_or("?");
    let size = d.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
    let model = d.get("model").and_then(|x| x.as_str()).unwrap_or("").trim();
    let tran = d.get("tran").and_then(|x| x.as_str()).unwrap_or("").trim();
    let ptt = d
        .get("pttype")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim();
    format!(
        "{path:<14} {size:>10}  {model:<20} {tran:<8} {ptt}",
        size = human(size)
    )
}

#[derive(Default)]
struct App {
    disk_path: Option<String>,
    selected_value: Option<String>,
    pending: Vec<Op>,
}

impl App {
    fn ops_for(&self, path: &str) -> Vec<&Op> {
        self.pending.iter().filter(|o| o.device == path).collect()
    }
    /// Apply queued operations to an in-memory view and recompute free space
    /// so unallocated regions are always distinct pieces in the graph/table.
    fn apply_pending_view(&self, disk: &Disk) -> Vec<Partition> {
        let mut parts: Vec<Partition> = disk
            .parts
            .iter()
            .filter(|p| p.kind == "partition")
            .cloned()
            .collect();
        let ops: Vec<Op> = self
            .pending
            .iter()
            .filter(|o| o.device == disk.path)
            .cloned()
            .collect();
        if ops.iter().any(|o| o.kind == "mklabel") {
            parts.clear();
        }
        for op in &ops {
            match op.kind.as_str() {
                "delete" => {
                    if let Some(n) = op.details.get("number").and_then(|x| x.as_u64()) {
                        parts.retain(|p| p.num != Some(n as u32));
                    }
                }
                "format" => {
                    if let Some(n) = op.details.get("number").and_then(|x| x.as_u64())
                        && let Some(p) = parts.iter_mut().find(|p| p.num == Some(n as u32))
                    {
                        p.fs = op
                            .details
                            .get("fs")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .into();
                        p.label = op
                            .details
                            .get("label")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .into();
                    }
                }
                "label" => {
                    if let Some(n) = op.details.get("number").and_then(|x| x.as_u64())
                        && let Some(p) = parts.iter_mut().find(|p| p.num == Some(n as u32))
                    {
                        p.partlabel = op
                            .details
                            .get("label")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .into();
                    }
                }
                "flag" => {
                    if let Some(n) = op.details.get("number").and_then(|x| x.as_u64())
                        && let Some(p) = parts.iter_mut().find(|p| p.num == Some(n as u32))
                    {
                        let flag = op
                            .details
                            .get("flag")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        let state = op
                            .details
                            .get("state")
                            .and_then(|x| x.as_str())
                            .unwrap_or("on");
                        p.flags.retain(|f| f != flag);
                        if state == "on" && !flag.is_empty() {
                            p.flags.push(flag.to_string());
                        }
                    }
                }
                "resize" => {
                    if let Some(n) = op.details.get("number").and_then(|x| x.as_u64())
                        && let Some(p) = parts.iter_mut().find(|p| p.num == Some(n as u32))
                    {
                        let s = op
                            .details
                            .get("start_mib")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(p.start_mib);
                        let e = op
                            .details
                            .get("end_mib")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(p.end_mib);
                        p.start_mib = s;
                        p.end_mib = e;
                        p.size_bytes = ((e - s) * 1024.0 * 1024.0).max(0.0) as u64;
                    }
                }
                "new" => {
                    let s = op
                        .details
                        .get("start_mib")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(0.0);
                    let e = op
                        .details
                        .get("end_mib")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(0.0);
                    let num = op
                        .details
                        .get("preview_number")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0) as u32;
                    parts.push(Partition {
                        kind: "partition".into(),
                        num: Some(num),
                        path: Some(part_path_for(&disk.path, num)),
                        _name: String::new(),
                        start_mib: s,
                        end_mib: e,
                        size_bytes: ((e - s) * 1024.0 * 1024.0).max(0.0) as u64,
                        fs: op
                            .details
                            .get("fs")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        label: op
                            .details
                            .get("label")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        flags: vec![],
                        mounted: vec![],
                        partlabel: String::new(),
                    });
                }
                _ => {}
            }
        }
        parts.sort_by(|a, b| a.start_mib.total_cmp(&b.start_mib));
        let total_mib = mib(disk.size_bytes);
        let mut free = Vec::new();
        let mut cursor = 0.0_f64;
        for p in &parts {
            if p.start_mib > cursor + 1.0 {
                free.push(free_piece(cursor, p.start_mib.min(total_mib)));
            }
            cursor = cursor.max(p.end_mib);
        }
        if total_mib > cursor + 1.0 {
            free.push(free_piece(cursor, total_mib));
        }
        parts.extend(free);
        parts.sort_by(|a, b| a.start_mib.total_cmp(&b.start_mib));
        parts
    }
}

fn color_for(fs: &str, pending: bool) -> &'static str {
    if pending {
        return "#d9a05b";
    }
    match fs.to_lowercase().as_str() {
        "ext4" => "#6aa84f",
        "ext3" => "#7cb85d",
        "ext2" => "#8ec46d",
        "btrfs" => "#4fa37e",
        "xfs" => "#5b9bd5",
        "f2fs" => "#6da8c4",
        "ntfs" => "#659bd5",
        "fat32" | "vfat" => "#9cc8ff",
        "exfat" => "#7bb6e8",
        "linux-swap" | "swap" => "#c98b7c",
        "free" => "#4f594d",
        _ => "#5a8f6b",
    }
}

fn target_value(p: &Partition) -> String {
    if p.kind == "free" {
        format!("free:{:.2}:{:.2}", p.start_mib, p.end_mib)
    } else {
        format!("part:{}", p.num.unwrap_or(0))
    }
}

fn diagram_items(app: &App, disk: &Disk) -> Vec<Value> {
    let mut pending_nums: std::collections::HashSet<u32> = std::collections::HashSet::new();
    for op in app.ops_for(&disk.path) {
        for k in ["number", "preview_number"] {
            if let Some(n) = op.details.get(k).and_then(|x| x.as_u64()) {
                pending_nums.insert(n as u32);
            }
        }
    }
    let mut view = app.apply_pending_view(disk);
    if view.is_empty() {
        // ratl rejects an empty shape_graph; show the whole disk as free.
        view.push(free_piece(0.0, mib(disk.size_bytes).max(1.0)));
    }
    let free_color = color_for("free", false).to_string();
    view.into_iter()
        .map(|p| {
            let (label, color, value) = if p.kind == "free" {
                (
                    format!("free {}", human(p.size_bytes)),
                    free_color.clone(),
                    target_value(&p),
                )
            } else {
                let fs = if p.fs.is_empty() {
                    "?".to_string()
                } else {
                    p.fs.clone()
                };
                let label = format!("{} {} {}", p.num.unwrap_or(0), fs, human(p.size_bytes));
                let pending = p.num.map(|n| pending_nums.contains(&n)).unwrap_or(false);
                let color = color_for(&p.fs, pending).to_string();
                (label, color, target_value(&p))
            };
            json!({
                "label": label,
                "size": (p.size_bytes as f64 / (1024.0 * 1024.0)).max(0.5),
                "color": color,
                "value": value,
            })
        })
        .collect()
}

fn partition_table(app: &App, disk: &Disk) -> (Vec<Value>, Vec<String>) {
    let rows: Vec<(String, String, String, String, String, String, String)> = app
        .apply_pending_view(disk)
        .into_iter()
        .filter(|p| p.kind == "partition" || p.kind == "free")
        .map(|p| {
            if p.kind == "free" {
                (
                    "-".into(),
                    "unallocated".into(),
                    "-".into(),
                    human(p.size_bytes),
                    format!("{:.1}-{:.1} MiB", p.start_mib, p.end_mib),
                    "".into(),
                    target_value(&p),
                )
            } else {
                (
                    p.num.unwrap_or(0).to_string(),
                    p.path
                        .clone()
                        .unwrap_or_else(|| format!("(new #{})", p.num.unwrap_or(0))),
                    if p.fs.is_empty() {
                        "-".into()
                    } else {
                        p.fs.clone()
                    },
                    human(p.size_bytes),
                    if p.label.is_empty() {
                        p.partlabel.clone()
                    } else {
                        p.label.clone()
                    },
                    p.flags.join(","),
                    target_value(&p),
                )
            }
        })
        .collect();
    if rows.is_empty() {
        return (
            vec![json!({"cells":["-","(no partitions)","-","-","-",""],"value":"none"})],
            vec!["none".into()],
        );
    }
    let values = rows.iter().map(|r| r.6.clone()).collect();
    let table_rows = rows
        .into_iter()
        .map(|r| json!({"cells":[r.0,r.1,r.2,r.3,r.4,r.5],"value":r.6}))
        .collect();
    (table_rows, values)
}

fn header_line(disk: &Disk, pending_count: usize) -> String {
    let used: u64 = disk
        .parts
        .iter()
        .filter(|p| p.kind == "partition")
        .map(|p| p.size_bytes)
        .sum();
    let free = disk.size_bytes.saturating_sub(used);
    let parts = disk.parts.iter().filter(|p| p.kind == "partition").count();
    format!(
        "{}  {}  {}  {} parts  {} free  pending: {}",
        disk.path,
        human(disk.size_bytes),
        disk.pttype,
        parts,
        human(free),
        pending_count
    )
}

fn main_dialog(app: &App, disk: &Disk) -> Value {
    let (table_rows, row_values) = partition_table(app, disk);
    let mut selected = 0usize;
    if let Some(sel) = &app.selected_value {
        for (i, value) in row_values.iter().enumerate() {
            if value == sel {
                selected = i;
                break;
            }
        }
    }
    let pending = app.ops_for(&disk.path);
    let pending_text = if pending.is_empty() {
        "Pending: none  |  right-click Actions for partition functions".to_string()
    } else {
        let mut lines = vec![format!("Pending ({}):", pending.len())];
        for (i, op) in pending.iter().enumerate() {
            lines.push(format!("  {}. {}", i + 1, op.desc));
        }
        lines.join("\n")
    };
    let actions_menu = json!([
        {"label":"Info","value":"info"},{"label":"New partition","value":"new"},{"label":"Delete","value":"delete","kind":"danger"},
        {"label":"Resize/Move","value":"resize"},{"label":"Format","value":"format"},{"label":"Flags","value":"flags"},
        {"label":"Name/Label","value":"label"},{"label":"New table (GPT)","value":"gpt","kind":"danger"},{"label":"New table (MSDOS)","value":"msdos","kind":"danger"},
        {"label":"Show queue","value":"queue"},{"label":"Undo last","value":"undo"},{"label":"Clear queue","value":"clear","kind":"danger"}
    ]);
    json!({
        "title": format!("rparted · {}", disk.path), "width":"96%","min_width":78,"max_width":130,"padding":0,"gap":0,
        "children":[
            {"type":"label","text": header_line(disk, pending.len())},
            {"type":"shape_graph","id":"map","height":2,"legend":false,"items": diagram_items(app,disk)},
            {"type":"separator"},
            {"type":"table","id":"part","headers":["#","Path","FS","Size","Name/Label","Flags"],"rows":table_rows,"selected":selected,"height":8,"align":["right","left","left","right","left","left"],"border":"plain","borders":"horizontal","padding":{"left":1,"right":1}},
            {"type":"label","text":pending_text,"style":{"dim":true}}
        ],
        "buttons":[
            {"id":"quit","label":"Quit","action":"cancel"},
            {"id":"device","label":"Device","action":"submit"},
            {"id":"actions","label":"Actions","action":"submit","dropdown_on":"both","menu":actions_menu},
            {"id":"apply","label": if pending.is_empty(){"Apply".to_string()} else {format!("Apply ({})", pending.len())}, "action":"submit", "kind": if pending.is_empty(){"primary"} else {"danger"}}
        ]
    })
}
fn main_screen(app: &App, disk: &Disk) -> Option<Value> {
    ratl_run(main_dialog(app, disk))
}

fn selected_target(r: &Value) -> (String, Value) {
    let v = r
        .get("values")
        .and_then(|x| x.get("part"))
        .and_then(|x| x.as_str())
        .unwrap_or("none");
    if let Some(rest) = v.strip_prefix("part:") {
        return ("part".into(), json!(rest.parse::<u32>().unwrap_or(0)));
    }
    if let Some(rest) = v.strip_prefix("free:") {
        let parts: Vec<&str> = rest.splitn(2, ':').collect();
        if parts.len() == 2 {
            return (
                "free".into(),
                json!({"start":parts[0].parse::<f64>().unwrap_or(0.0),"end":parts[1].parse::<f64>().unwrap_or(0.0)}),
            );
        }
    }
    ("none".into(), json!(null))
}

fn find_part(disk: &Disk, num: u32) -> Option<&Partition> {
    disk.parts
        .iter()
        .find(|p| p.kind == "partition" && p.num == Some(num))
}
fn _find_free(disk: &Disk, start: f64, end: f64) -> Option<&Partition> {
    disk.parts.iter().find(|p| {
        p.kind == "free" && (p.start_mib - start).abs() < 0.02 && (p.end_mib - end).abs() < 0.02
    })
}

fn select_disk(app: &mut App) -> Option<String> {
    let disks = list_disks();
    if disks.is_empty() {
        message(
            "rparted",
            "No disks found. Run as root or check permissions.",
            "72%",
        );
        return None;
    }
    let options: Vec<Value> = disks.iter().map(|d| json!({"label":disk_label(d), "value": d.get("path").and_then(|x|x.as_str()).unwrap_or("")})).collect();
    let mut selected = 0usize;
    if let Some(cur) = &app.disk_path {
        for (i, o) in options.iter().enumerate() {
            if o.get("value").and_then(|x| x.as_str()) == Some(cur) {
                selected = i;
                break;
            }
        }
    }
    let r = ratl_run(
        json!({"title":"rparted — select device","width":"96%","min_width":72,"max_width":120,"padding":0,
        "children":[{"type":"label","text":"Select a disk device. Partitioning can destroy data.","style":{"dim":true}},
            {"type":"select","id":"disk","navigation":"options","options":options,"selected":selected}],
        "buttons":[{"id":"cancel","label":"Quit","action":"cancel"},{"id":"refresh","label":"Refresh","action":"submit"},{"id":"ok","label":"Open","action":"submit","kind":"primary"}]}),
    )?;
    let btn = outcome_button_id(&r);
    if btn == "refresh" {
        return select_disk(app);
    }
    if outcome_action(&r) != "submit" {
        return None;
    }
    let v = r
        .get("values")
        .and_then(|x| x.get("disk"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if v.is_empty() { None } else { Some(v) }
}

fn show_queue(app: &App, disk: &Disk) {
    let ops = app.ops_for(&disk.path);
    let mut lines: Vec<String> = vec![];
    lines.push("Pending queue:".into());
    if ops.is_empty() {
        lines.push("  (none)".into());
    }
    for (i, o) in ops.iter().enumerate() {
        lines.push(format!("  {}. {}", i + 1, o.desc));
    }
    lines.push("".into());
    lines.push("Resulting layout (preview):".into());
    for p in app.apply_pending_view(disk) {
        if p.kind == "free" {
            lines.push(format!(
                "  -  free            {:>10}  {:.1}-{:.1} MiB",
                human(p.size_bytes),
                p.start_mib,
                p.end_mib
            ));
        } else {
            lines.push(
                format!(
                    "  {:>2} {:<16} {:<8} {:>10}  {}",
                    p.num.unwrap_or(0),
                    p.path.clone().unwrap_or_else(|| "(new)".into()),
                    if p.fs.is_empty() { "-" } else { &p.fs },
                    human(p.size_bytes),
                    if p.label.is_empty() {
                        &p.partlabel
                    } else {
                        &p.label
                    }
                )
                .trim_end()
                .to_string(),
            );
        }
    }
    message("Pending operations", &lines.join("\n"), "92%");
}

fn queue_op(app: &mut App, _disk: &Disk, op: Op) {
    app.pending.push(op);
}

fn action_info(_app: &App, disk: &Disk, target: (&str, &Value)) {
    match target.0 {
        "part" => {
            let num = target.1.as_u64().unwrap_or(0) as u32;
            if let Some(p) = find_part(disk, num) {
                let txt = format!(
                    "Path: {}\nPartition: {}\nName: {}\nLabel: {}\nFile system: {}\nSize: {} ({} B)\nStart: {:.2} MiB\nEnd: {:.2} MiB\nFlags: {}\nMounted: {}",
                    p.path.clone().unwrap_or_default(),
                    num,
                    if p.partlabel.is_empty() {
                        "-"
                    } else {
                        &p.partlabel
                    },
                    if p.label.is_empty() { "-" } else { &p.label },
                    if p.fs.is_empty() { "-" } else { &p.fs },
                    human(p.size_bytes),
                    p.size_bytes,
                    p.start_mib,
                    p.end_mib,
                    if p.flags.is_empty() {
                        "(none)".into()
                    } else {
                        p.flags.join(",")
                    },
                    if p.mounted.is_empty() {
                        "(not mounted)".into()
                    } else {
                        p.mounted.join(", ")
                    }
                );
                message("Partition information", &txt, "72%");
            } else {
                message("Partition info", "Partition not found.", "60%");
            }
        }
        "free" => {
            let start = target
                .1
                .get("start")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            let end = target.1.get("end").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let size = ((end - start) * 1024.0 * 1024.0).max(0.0) as u64;
            message(
                "Unallocated space",
                &format!(
                    "Start: {:.2} MiB\nEnd: {:.2} MiB\nSize: {}",
                    start,
                    end,
                    human(size)
                ),
                "60%",
            );
        }
        _ => message("Information", "No selection.", "50%"),
    }
}

fn fs_choices() -> Vec<(&'static str, &'static str, Option<&'static str>)> {
    vec![
        ("unformatted", "unformatted", None),
        ("ext4", "ext4", Some("mkfs.ext4")),
        ("ext3", "ext3", Some("mkfs.ext3")),
        ("ext2", "ext2", Some("mkfs.ext2")),
        ("btrfs", "btrfs", Some("mkfs.btrfs")),
        ("xfs", "xfs", Some("mkfs.xfs")),
        ("f2fs", "f2fs", Some("mkfs.f2fs")),
        ("ntfs", "ntfs", Some("mkfs.ntfs")),
        ("fat32", "fat32", Some("mkfs.vfat")),
        ("exfat", "exfat", Some("mkfs.exfat")),
        ("linux-swap", "linux-swap", Some("mkswap")),
    ]
}

fn action_new(app: &mut App, disk: &Disk, target: (&str, &Value)) {
    if target.0 != "free" {
        message("New partition", "Select an unallocated space first.", "60%");
        return;
    }
    let start = target
        .1
        .get("start")
        .and_then(|x| x.as_f64())
        .unwrap_or(0.0);
    let end = target.1.get("end").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let max_size = (end - start).max(1.0);
    let fs_options: Vec<Value> = fs_choices()
        .into_iter()
        .map(|(label, val, tool)| {
            let note = match tool {
                Some(t) if !have(t) => " (missing tool)",
                _ => "",
            };
            json!({"label": format!("{}{}", label, note), "value": val})
        })
        .collect();
    let r = match ratl_run(
        json!({"title":"Create new partition","width":"76%","min_width":64,"max_width":110,"padding":0,
        "children":[{"type":"label","text":format!("Unallocated: {:.2} MiB -> {:.2} MiB ({})",start,end,human(((end-start)*1024.0*1024.0) as u64))},
            {"type":"text","id":"start","label":"Free space before (MiB)","value":"1"},
            {"type":"text","id":"size","label":"New size (MiB)","value":format!("{}", (max_size-2.0).max(1.0) as i64)},
            {"type":"select","id":"fs","label":"File system","options":fs_options,"selected":1},
            {"type":"text","id":"label","label":"Partition name/label (optional)","value":""},
            {"type":"label","text":"The operation is queued. Nothing is written until Apply.","style":{"dim":true}}],
        "buttons":[{"label":"Cancel","action":"cancel"},{"label":"Reset","action":"reset"},{"label":"Add to queue","action":"submit","kind":"primary"}]}),
    ) {
        Some(v) => v,
        None => return,
    };
    if !outcome_submitted(&r) {
        return;
    }
    let vals = r.get("values").cloned().unwrap_or(json!({}));
    let before = vals
        .get("start")
        .and_then(|x| x.as_str())
        .unwrap_or("1")
        .parse::<f64>()
        .unwrap_or(1.0);
    let size_mib = vals
        .get("size")
        .and_then(|x| x.as_str())
        .unwrap_or("0")
        .parse::<f64>()
        .unwrap_or(0.0);
    if before < 0.0 || size_mib <= 0.0 {
        message("New partition", "Invalid size.", "50%");
        return;
    }
    let p_start = start + before;
    let p_end = p_start + size_mib;
    if p_start < start || p_end > end + 0.01 {
        message(
            "New partition",
            "Requested partition does not fit in the selected free space.",
            "70%",
        );
        return;
    }
    let fs = vals
        .get("fs")
        .and_then(|x| x.as_str())
        .unwrap_or("unformatted")
        .to_string();
    let label = vals
        .get("label")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    // compute preview number
    let mut nums: Vec<u32> = app
        .apply_pending_view(disk)
        .iter()
        .filter(|p| p.kind == "partition")
        .filter_map(|p| p.num)
        .collect();
    nums.sort();
    let next_num = nums.last().copied().unwrap_or(0) + 1;
    let op = Op {
        kind: "new".into(),
        desc: format!(
            "Create {} partition {:.2}-{:.2} MiB on {}",
            fs, p_start, p_end, disk.path
        ),
        device: disk.path.clone(),
        details: json!({"start_mib":p_start,"end_mib":p_end,"fs":fs,"label":label,"pttype":disk.pttype,"preview_number":next_num}),
    };
    queue_op(app, disk, op);
}

fn action_delete(app: &mut App, disk: &Disk, target: (&str, &Value)) {
    if target.0 != "part" {
        message("Delete partition", "Select a partition first.", "60%");
        return;
    }
    let num = target.1.as_u64().unwrap_or(0) as u32;
    let p = match find_part(disk, num) {
        Some(p) => p.clone(),
        None => {
            message("Delete partition", "Partition not found.", "60%");
            return;
        }
    };
    if !p.mounted.is_empty() {
        message(
            "Delete partition",
            &format!(
                "{} is mounted ({}). Unmount before deletion.",
                p.path.clone().unwrap_or_default(),
                p.mounted.join(", ")
            ),
            "70%",
        );
        return;
    }
    if !confirm(
        "Delete partition",
        &format!(
            "Queue deletion of {} ({}, {})?\nThis will be applied only after Apply.",
            p.path.clone().unwrap_or_default(),
            if p.fs.is_empty() { "unknown" } else { &p.fs },
            human(p.size_bytes)
        ),
        "Queue delete",
        true,
    ) {
        return;
    }
    queue_op(
        app,
        disk,
        Op {
            kind: "delete".into(),
            desc: format!("Delete partition {}", p.path.clone().unwrap_or_default()),
            device: disk.path.clone(),
            details: json!({"number":num,"path":p.path,"start_mib":p.start_mib,"end_mib":p.end_mib}),
        },
    );
}

fn action_format(app: &mut App, disk: &Disk, target: (&str, &Value)) {
    if target.0 != "part" {
        message("Format partition", "Select a partition first.", "60%");
        return;
    }
    let num = target.1.as_u64().unwrap_or(0) as u32;
    let p = match find_part(disk, num) {
        Some(p) => p.clone(),
        None => {
            message("Format partition", "Partition not found.", "60%");
            return;
        }
    };
    if !p.mounted.is_empty() {
        message(
            "Format partition",
            &format!(
                "{} is mounted. Unmount before formatting.",
                p.path.clone().unwrap_or_default()
            ),
            "70%",
        );
        return;
    }
    let mut sel = 0usize;
    let mut fs_options = vec![];
    for (i, (label, val, tool)) in fs_choices().into_iter().enumerate() {
        let note = match tool {
            Some(t) if !have(t) => " (missing tool)",
            _ => "",
        };
        if val == p.fs {
            sel = i;
        }
        fs_options.push(json!({"label":format!("{}{}",label,note),"value":val}));
    }
    let r = match ratl_run(
        json!({"title":format!("Format {}", p.path.clone().unwrap_or_default()),"width":"70%","min_width":56,"max_width":100,"padding":0,
        "children":[{"type":"label","text":format!("Partition: {}  Current: {}  Size: {}", p.path.clone().unwrap_or_default(), if p.fs.is_empty(){"-"} else {&p.fs}, human(p.size_bytes))},
            {"type":"select","id":"fs","label":"New file system","options":fs_options,"selected":sel},
            {"type":"text","id":"label","label":"Label (optional)","value": if p.label.is_empty(){p.partlabel.clone()} else {p.label.clone()}},
            {"type":"label","text":"Formatting destroys data on the partition. Queued until Apply.","style":{"dim":true,"fg":"#d97583"}}],
        "buttons":[{"label":"Cancel","action":"cancel"},{"label":"Reset","action":"reset:label"},{"label":"Add to queue","action":"submit","kind":"primary"}]}),
    ) {
        Some(v) => v,
        None => return,
    };
    if !outcome_submitted(&r) {
        return;
    }
    let vals = r.get("values").cloned().unwrap_or(json!({}));
    let fs = vals
        .get("fs")
        .and_then(|x| x.as_str())
        .unwrap_or("unformatted")
        .to_string();
    let label = vals
        .get("label")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    queue_op(
        app,
        disk,
        Op {
            kind: "format".into(),
            desc: format!("Format {} as {}", p.path.clone().unwrap_or_default(), fs),
            device: disk.path.clone(),
            details: json!({"number":num,"path":p.path,"fs":fs,"label":label}),
        },
    );
}

fn action_resize(app: &mut App, disk: &Disk, target: (&str, &Value)) {
    if target.0 != "part" {
        message("Resize/Move", "Select a partition first.", "60%");
        return;
    }
    let num = target.1.as_u64().unwrap_or(0) as u32;
    let p = match find_part(disk, num) {
        Some(p) => p.clone(),
        None => {
            message("Resize/Move", "Partition not found.", "60%");
            return;
        }
    };
    if !p.mounted.is_empty() {
        message(
            "Resize/Move",
            &format!(
                "{} is mounted. Unmount before resize/move.",
                p.path.clone().unwrap_or_default()
            ),
            "70%",
        );
        return;
    }
    let r = match ratl_run(
        json!({"title":format!("Resize/Move {}", p.path.clone().unwrap_or_default()),"width":"72%","min_width":58,"max_width":104,"padding":0,
        "children":[{"type":"label","text":format!("Partition: {}  FS: {}  Size: {}", p.path.clone().unwrap_or_default(), if p.fs.is_empty(){"-"} else {&p.fs}, human(p.size_bytes))},
            {"type":"label","text":format!("Current: {:.2} MiB -> {:.2} MiB", p.start_mib, p.end_mib),"style":{"dim":true}},
            {"type":"text","id":"start","label":"New start (MiB)","value":format!("{:.2}",p.start_mib)},
            {"type":"text","id":"end","label":"New end (MiB)","value":format!("{:.2}",p.end_mib)},
            {"type":"label","text":"Filesystem grow/shrink uses available tools. Move start is not supported.","style":{"dim":true}}],
        "buttons":[{"label":"Cancel","action":"cancel"},{"label":"Reset","action":"reset"},{"label":"Add to queue","action":"submit","kind":"primary"}]}),
    ) {
        Some(v) => v,
        None => return,
    };
    if !outcome_submitted(&r) {
        return;
    }
    let vals = r.get("values").cloned().unwrap_or(json!({}));
    let start = vals
        .get("start")
        .and_then(|x| x.as_str())
        .unwrap_or("0")
        .parse::<f64>()
        .unwrap_or(0.0);
    let end = vals
        .get("end")
        .and_then(|x| x.as_str())
        .unwrap_or("0")
        .parse::<f64>()
        .unwrap_or(0.0);
    if end <= start {
        message("Resize/Move", "End must be greater than start.", "60%");
        return;
    }
    queue_op(
        app,
        disk,
        Op {
            kind: "resize".into(),
            desc: format!(
                "Resize/Move {} to {:.2}-{:.2} MiB",
                p.path.clone().unwrap_or_default(),
                start,
                end
            ),
            device: disk.path.clone(),
            details: json!({"number":num,"path":p.path,"fs":p.fs,"old_start":p.start_mib,"old_end":p.end_mib,"start_mib":start,"end_mib":end}),
        },
    );
}

fn action_flags(app: &mut App, disk: &Disk) {
    let parts: Vec<Partition> = app
        .apply_pending_view(disk)
        .into_iter()
        .filter(|p| p.kind == "partition")
        .collect();
    if parts.is_empty() {
        message("Flags", "No partitions.", "50%");
        return;
    }
    let opts: Vec<Value> = parts.iter().map(|p| json!({"label":format!("{} {} ({})", p.num.unwrap_or(0), p.path.clone().unwrap_or_default(), if p.flags.is_empty(){"no flags".into()} else {p.flags.join(",")}), "value": p.num.unwrap_or(0).to_string()})).collect();
    let flag_opts: Vec<Value> = [
        "boot",
        "esp",
        "bios_grub",
        "legacy_boot",
        "msftres",
        "hidden",
    ]
    .iter()
    .map(|f| json!({"label":f,"value":f}))
    .collect();
    let r = match ratl_run(
        json!({"title":"Manage flags","width":"72%","min_width":60,"max_width":100,"padding":0,
        "children":[{"type":"label","text":"Select partition and flag to toggle (queued until Apply)."},
            {"type":"select","id":"part","label":"Partition","options":opts,"selected":0},
            {"type":"select","id":"flag","label":"Flag","options":flag_opts,"selected":0},
            {"type":"select","id":"state","label":"State","options":[{"label":"on","value":"on"},{"label":"off","value":"off"}],"selected":0}],
        "buttons":[{"label":"Cancel","action":"cancel"},{"label":"Add to queue","action":"submit","kind":"primary"}]}),
    ) {
        Some(v) => v,
        None => return,
    };
    if !outcome_submitted(&r) {
        return;
    }
    let vals = r.get("values").cloned().unwrap_or(json!({}));
    let num = vals
        .get("part")
        .and_then(|x| x.as_str())
        .unwrap_or("0")
        .parse::<u32>()
        .unwrap_or(0);
    let flag = vals
        .get("flag")
        .and_then(|x| x.as_str())
        .unwrap_or("boot")
        .to_string();
    let state = vals
        .get("state")
        .and_then(|x| x.as_str())
        .unwrap_or("on")
        .to_string();
    let p = match find_part(disk, num) {
        Some(p) => p.clone(),
        None => return,
    };
    queue_op(
        app,
        disk,
        Op {
            kind: "flag".into(),
            desc: format!(
                "Set flag {}={} on {}",
                flag,
                state,
                p.path.clone().unwrap_or_default()
            ),
            device: disk.path.clone(),
            details: json!({"number":num,"path":p.path,"flag":flag,"state":state}),
        },
    );
}

fn action_label(app: &mut App, disk: &Disk) {
    let parts: Vec<Partition> = app
        .apply_pending_view(disk)
        .into_iter()
        .filter(|p| p.kind == "partition")
        .collect();
    if parts.is_empty() {
        message("Label", "No partitions.", "50%");
        return;
    }
    let opts: Vec<Value> = parts.iter().map(|p| json!({"label":format!("{} {} ({})", p.num.unwrap_or(0), p.path.clone().unwrap_or_default(), if !p.label.is_empty(){&p.label} else if !p.partlabel.is_empty(){&p.partlabel} else {"-"}), "value": p.num.unwrap_or(0).to_string()})).collect();
    let r = match ratl_run(
        json!({"title":"Set partition name/label","width":"72%","min_width":60,"max_width":100,"padding":0,
        "children":[{"type":"select","id":"part","label":"Partition","options":opts,"selected":0},
            {"type":"text","id":"label","label":"New name/label","value":""},
            {"type":"label","text":"For GPT this sets the partition name (parted name). Filesystem labels use format.","style":{"dim":true}}],
        "buttons":[{"label":"Cancel","action":"cancel"},{"label":"Add to queue","action":"submit","kind":"primary"}]}),
    ) {
        Some(v) => v,
        None => return,
    };
    if !outcome_submitted(&r) {
        return;
    }
    let vals = r.get("values").cloned().unwrap_or(json!({}));
    let num = vals
        .get("part")
        .and_then(|x| x.as_str())
        .unwrap_or("0")
        .parse::<u32>()
        .unwrap_or(0);
    let label = vals
        .get("label")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let p = match find_part(disk, num) {
        Some(p) => p.clone(),
        None => return,
    };
    queue_op(
        app,
        disk,
        Op {
            kind: "label".into(),
            desc: format!(
                "Set name on {} to '{}'",
                p.path.clone().unwrap_or_default(),
                label
            ),
            device: disk.path.clone(),
            details: json!({"number":num,"path":p.path,"label":label}),
        },
    );
}

fn action_mklabel(app: &mut App, disk: &Disk, pttype: &str) {
    if !app.ops_for(&disk.path).is_empty() {
        if !confirm(
            "New partition table",
            "This will clear the pending queue for this disk and queue a new partition table. Continue?",
            "Continue",
            true,
        ) {
            return;
        }
        app.pending.retain(|o| o.device != disk.path);
    }
    if !confirm(
        "New partition table",
        &format!(
            "Queue creation of a new {} partition table on {}?\nThis erases all existing partition entries when applied.",
            pttype, disk.path
        ),
        "Queue",
        true,
    ) {
        return;
    }
    queue_op(
        app,
        disk,
        Op {
            kind: "mklabel".into(),
            desc: format!("Create new {} partition table on {}", pttype, disk.path),
            device: disk.path.clone(),
            details: json!({"pttype":pttype}),
        },
    );
}

fn apply_ops(app: &mut App, disk: &Disk) {
    let ops: Vec<Op> = app.ops_for(&disk.path).into_iter().cloned().collect();
    if ops.is_empty() {
        if app.pending.is_empty() {
            message("Apply operations", "No pending operations.", "60%");
        } else {
            let text = format!(
                "No pending operations for this device, but there are queued operations:\n\n{}",
                app.pending
                    .iter()
                    .map(|o| format!("- [{}] {}", o.device, o.desc))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            message("Apply operations", &text, "80%");
        }
        return;
    }
    let text = format!(
        "The following operations will be executed in order:\n\n{}\n\nThis may destroy data. Continue?",
        ops.iter()
            .enumerate()
            .map(|(i, o)| format!("{}. {}", i + 1, o.desc))
            .collect::<Vec<_>>()
            .join("\n")
    );
    if !confirm("Apply all operations", &text, "Apply", true) {
        return;
    }
    let mut log: Vec<String> = vec![];
    let mut ok_all = true;
    let mut remaining_from: Option<usize> = None;
    for (i, op) in ops.iter().enumerate() {
        let (rc, out) = apply_one(op);
        log.push(format!(
            "[{}/{}] {}\n$ rc={}\n{}",
            i + 1,
            ops.len(),
            op.desc,
            rc,
            out.trim()
        ));
        if rc != 0 {
            ok_all = false;
            log.push("--- STOPPED on error ---".into());
            remaining_from = Some(i);
            break;
        }
    }
    if let Some(i) = remaining_from {
        let remaining: Vec<Op> = ops[i..].to_vec();
        app.pending.retain(|o| o.device != disk.path);
        app.pending.extend(remaining);
    } else {
        app.pending.retain(|o| o.device != disk.path);
    }
    let _ = run_cmd(&["partprobe".into(), disk.path.clone()], true, None);
    let _ = run_cmd(&["udevadm".into(), "settle".into()], true, None);
    let report = log
        .iter()
        .rev()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n\n");
    if ok_all {
        message(
            "Apply completed",
            &format!("All operations completed successfully.\n\n{report}"),
            "92%",
        );
    } else {
        message(
            "Apply failed",
            &format!(
                "An operation failed. Remaining operations were kept in the queue.\n\n{report}"
            ),
            "96%",
        );
    }
}

fn detect_last_partnum(device: &str) -> Option<u32> {
    let (rc, out) = run_cmd(
        &[
            "parted".into(),
            "-sm".into(),
            device.into(),
            "unit".into(),
            "MiB".into(),
            "print".into(),
        ],
        true,
        None,
    );
    if rc != 0 {
        return None;
    }
    let mut nums = vec![];
    for line in out.lines() {
        let l = line.trim().trim_end_matches(';');
        if l.is_empty() || l.starts_with("BYT;") || l.starts_with(&format!("{device}:")) {
            continue;
        }
        let f: Vec<&str> = l.split(':').collect();
        if let Some(n) = f.first().and_then(|x| x.parse::<u32>().ok()) {
            nums.push(n);
        }
    }
    nums.into_iter().max()
}

fn resolve_part_number(
    disk: &Disk,
    requested: u32,
    start_mib: Option<f64>,
    end_mib: Option<f64>,
    path_hint: Option<&str>,
) -> u32 {
    let parts: Vec<&Partition> = disk
        .parts
        .iter()
        .filter(|p| p.kind == "partition")
        .collect();
    if let (Some(start_mib), Some(end_mib)) = (start_mib, end_mib)
        && let Some(p) = parts
            .iter()
            .find(|p| (p.start_mib - start_mib).abs() <= 1.0 && (p.end_mib - end_mib).abs() <= 1.0)
    {
        return p.num.unwrap_or(0);
    }
    if let Some(path_hint) = path_hint
        && !path_hint.is_empty()
        && let Some(p) = parts.iter().find(|p| p.path.as_deref() == Some(path_hint))
    {
        return p.num.unwrap_or(0);
    }
    if requested != 0 && parts.iter().any(|p| p.num == Some(requested)) {
        return requested;
    }
    0
}

fn mkfs_cmd(path: &str, fs: &str, label: &str) -> (i32, String) {
    let l = label.to_string();
    let args: Vec<String> = match fs {
        "ext4" => {
            let mut a = vec!["mkfs.ext4".into(), "-F".into()];
            if !l.is_empty() {
                a.push("-L".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "ext3" => {
            let mut a = vec!["mkfs.ext3".into(), "-F".into()];
            if !l.is_empty() {
                a.push("-L".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "ext2" => {
            let mut a = vec!["mkfs.ext2".into(), "-F".into()];
            if !l.is_empty() {
                a.push("-L".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "btrfs" => {
            let mut a = vec!["mkfs.btrfs".into(), "-f".into()];
            if !l.is_empty() {
                a.push("-L".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "xfs" => {
            let mut a = vec!["mkfs.xfs".into(), "-f".into()];
            if !l.is_empty() {
                a.push("-L".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "f2fs" => {
            let mut a = vec!["mkfs.f2fs".into(), "-f".into()];
            if !l.is_empty() {
                a.push("-l".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "ntfs" => {
            let mut a = vec!["mkfs.ntfs".into(), "-F".into()];
            if !l.is_empty() {
                a.push("-L".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "fat32" => {
            let mut a = vec!["mkfs.vfat".into(), "-F".into(), "32".into()];
            if !l.is_empty() {
                a.push("-n".into());
                a.push(l.chars().take(11).collect());
            }
            a.push(path.into());
            a
        }
        "exfat" => {
            let mut a = vec!["mkfs.exfat".into()];
            if !l.is_empty() {
                a.push("-n".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "linux-swap" => {
            let mut a = vec!["mkswap".into()];
            if !l.is_empty() {
                a.push("-L".into());
                a.push(l);
            }
            a.push(path.into());
            a
        }
        "unformatted" | "" => {
            return (
                0,
                format!("No filesystem created for {path} (unformatted)."),
            );
        }
        _ => return (1, format!("Unsupported filesystem: {fs}")),
    };
    if !have(&args[0]) {
        return (127, format!("Missing tool: {}", args[0]));
    }
    run_cmd(&args, true, None)
}

fn apply_one(op: &Op) -> (i32, String) {
    match op.kind.as_str() {
        "mklabel" => {
            let pt = op
                .details
                .get("pttype")
                .and_then(|x| x.as_str())
                .unwrap_or("gpt");
            run_cmd(
                &[
                    "parted".into(),
                    "-s".into(),
                    op.device.clone(),
                    "mklabel".into(),
                    pt.into(),
                ],
                true,
                None,
            )
        }
        "delete" => {
            let requested = op
                .details
                .get("number")
                .and_then(|x| x.as_u64())
                .unwrap_or(0) as u32;
            let path_hint = op.details.get("path").and_then(|x| x.as_str());
            let start = op.details.get("start_mib").and_then(|x| x.as_f64());
            let end = op.details.get("end_mib").and_then(|x| x.as_f64());
            let number = match parse_parted(&op.device) {
                Ok(current) => resolve_part_number(&current, requested, start, end, path_hint),
                Err(error) => {
                    return (
                        1,
                        format!("Could not refresh partition table before deletion: {error}"),
                    );
                }
            };
            if number == 0 {
                return (
                    1,
                    format!(
                        "Partition #{requested} was not found at its queued location; refusing to delete a different partition."
                    ),
                );
            }
            run_cmd(
                &[
                    "parted".into(),
                    "-s".into(),
                    op.device.clone(),
                    "rm".into(),
                    number.to_string(),
                ],
                true,
                None,
            )
        }
        "flag" => {
            let n = op
                .details
                .get("number")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let flag = op
                .details
                .get("flag")
                .and_then(|x| x.as_str())
                .unwrap_or("boot");
            let state = op
                .details
                .get("state")
                .and_then(|x| x.as_str())
                .unwrap_or("on");
            run_cmd(
                &[
                    "parted".into(),
                    "-s".into(),
                    op.device.clone(),
                    "set".into(),
                    n.to_string(),
                    flag.into(),
                    state.into(),
                ],
                true,
                None,
            )
        }
        "label" => {
            let n = op
                .details
                .get("number")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let label = op
                .details
                .get("label")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            run_cmd(
                &[
                    "parted".into(),
                    "-s".into(),
                    op.device.clone(),
                    "name".into(),
                    n.to_string(),
                    label.into(),
                ],
                true,
                None,
            )
        }
        "format" => {
            let n = op
                .details
                .get("number")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let path = op
                .details
                .get("path")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| part_path_for(&op.device, n as u32));
            let fs = op
                .details
                .get("fs")
                .and_then(|x| x.as_str())
                .unwrap_or("unformatted");
            let label = op
                .details
                .get("label")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            mkfs_cmd(&path, fs, label)
        }
        "new" => {
            let fs = op.details.get("fs").and_then(|x| x.as_str()).unwrap_or("");
            let parted_fs = match fs {
                "ext4" => "ext4",
                "ext3" => "ext3",
                "ext2" => "ext2",
                "btrfs" => "btrfs",
                "xfs" => "xfs",
                "f2fs" => "f2fs",
                "ntfs" => "ntfs",
                "fat32" => "fat32",
                "linux-swap" => "linux-swap",
                _ => "",
            };
            let start = format!(
                "{:.2}MiB",
                op.details
                    .get("start_mib")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(1.0)
            );
            let end = format!(
                "{:.2}MiB",
                op.details
                    .get("end_mib")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(2.0)
            );
            let pttype = op
                .details
                .get("pttype")
                .and_then(|x| x.as_str())
                .unwrap_or("gpt");
            let label = op
                .details
                .get("label")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let mut cmd = vec![
                "parted".into(),
                "-s".into(),
                "-a".into(),
                "optimal".into(),
                op.device.clone(),
                "mkpart".into(),
            ];
            if pttype.eq_ignore_ascii_case("msdos") || pttype.eq_ignore_ascii_case("dvh") {
                cmd.push("primary".into());
            } else if pttype.eq_ignore_ascii_case("gpt") {
                // GNU Parted requires a name for GPT partitions. Use a stable
                // default when the user did not enter one; a queued `name`
                // operation can still rename it later.
                cmd.push(if label.is_empty() { "Partition" } else { label }.into());
            }
            if !parted_fs.is_empty() {
                cmd.push(parted_fs.into());
            }
            cmd.push(start);
            cmd.push(end);
            let (rc, out) = run_cmd(&cmd, true, None);
            if rc != 0 {
                return (rc, out);
            }
            let Some(new_num) = detect_last_partnum(&op.device) else {
                return (
                    1,
                    format!("{out}\nCould not determine created partition number."),
                );
            };
            let part = part_path_for(&op.device, new_num);
            let mut full = out;
            if !fs.is_empty() && fs != "unformatted" {
                let (rc2, o2) = mkfs_cmd(
                    &part,
                    fs,
                    op.details
                        .get("label")
                        .and_then(|x| x.as_str())
                        .unwrap_or(""),
                );
                full.push('\n');
                full.push_str(&o2);
                if rc2 != 0 {
                    return (rc2, full);
                }
            }
            let label = op
                .details
                .get("label")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if !label.is_empty() {
                let _ = run_cmd(
                    &[
                        "parted".into(),
                        "-s".into(),
                        op.device.clone(),
                        "name".into(),
                        new_num.to_string(),
                        label.into(),
                    ],
                    true,
                    None,
                );
            }
            (0, full)
        }
        "resize" => {
            let n = op
                .details
                .get("number")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let path = op
                .details
                .get("path")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| part_path_for(&op.device, n as u32));
            let fs = op
                .details
                .get("fs")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_lowercase();
            let old_start = op
                .details
                .get("old_start")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            let old_end = op
                .details
                .get("old_end")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            let start = op
                .details
                .get("start_mib")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            let end = op
                .details
                .get("end_mib")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            if (start - old_start).abs() > 0.02 {
                return (1,"Moving partition start is not implemented (risky). Only in-place end resize is supported right now.".into());
            }
            let old_size = old_end - old_start;
            let new_size = end - start;
            let mut out = String::new();
            if fs == "ext4" || fs == "ext3" || fs == "ext2" {
                if new_size < old_size - 0.02 {
                    if !have("resize2fs") {
                        return (127, "resize2fs not found (install e2fsprogs)".into());
                    }
                    let (rc, o) = run_cmd(
                        &["e2fsck".into(), "-f".into(), "-y".into(), path.clone()],
                        true,
                        None,
                    );
                    out.push_str(&o);
                    out.push('\n');
                    if rc != 0 && rc != 1 {
                        return (rc, out);
                    }
                    let target_k = ((new_size * 1024.0) as i64).to_string();
                    let (rc, o) = run_cmd(
                        &["resize2fs".into(), path.clone(), format!("{target_k}K")],
                        true,
                        None,
                    );
                    out.push_str(&o);
                    out.push('\n');
                    if rc != 0 {
                        return (rc, out);
                    }
                }
                let (rc, o) = run_cmd(
                    &[
                        "parted".into(),
                        "-s".into(),
                        op.device.clone(),
                        "resizepart".into(),
                        n.to_string(),
                        format!("{end:.2}MiB"),
                    ],
                    true,
                    None,
                );
                out.push_str(&o);
                out.push('\n');
                if rc != 0 {
                    return (rc, out);
                }
                if new_size > old_size + 0.02 {
                    if !have("resize2fs") {
                        return (127, format!("{out}resize2fs not found (install e2fsprogs)"));
                    }
                    let (rc, o) = run_cmd(&["resize2fs".into(), path.clone()], true, None);
                    out.push_str(&o);
                    return (rc, out);
                }
                return (0, out);
            }
            let (rc, o) = run_cmd(
                &[
                    "parted".into(),
                    "-s".into(),
                    op.device.clone(),
                    "resizepart".into(),
                    n.to_string(),
                    format!("{end:.2}MiB"),
                ],
                true,
                None,
            );
            out.push_str(&o);
            (rc, out)
        }
        _ => (1, format!("unknown operation: {}", op.kind)),
    }
}

fn main() -> Result<()> {
    // tty check is loose (ratl handles it) but be friendly
    if !have("parted") {
        eprintln!("rparted: parted is not installed");
        std::process::exit(1);
    }
    if !have("lsblk") {
        eprintln!("rparted: lsblk is not installed");
        std::process::exit(1);
    }
    let mut app = App::default();
    app.disk_path = select_disk(&mut app);
    if app.disk_path.is_none() {
        return Ok(());
    }
    loop {
        let path = app.disk_path.clone().unwrap();
        let disk = match parse_parted(&path) {
            Ok(d) => d,
            Err(e) => {
                message("rparted", &format!("Could not read {path}: {e}"), "80%");
                app.disk_path = select_disk(&mut app);
                if app.disk_path.is_none() {
                    return Ok(());
                }
                continue;
            }
        };
        let r = match main_screen(&app, &disk) {
            Some(v) => v,
            None => return Ok(()),
        };
        if let Some(raw) = r.get("button").and_then(|x| x.as_str())
            && raw.starts_with("__graph:map:")
        {
            app.selected_value = Some(raw.splitn(3, ':').nth(2).unwrap_or("").to_string());
            continue;
        }
        let action = outcome_action(&r);
        let mut btn = outcome_menu_item(&r).unwrap_or_else(|| outcome_button_id(&r));
        let target = selected_target(&r);
        let target_ref = (target.0.as_str(), &target.1);
        if btn == "quit" || action == "cancel" {
            if !app.ops_for(&disk.path).is_empty()
                && !confirm(
                    "Quit",
                    "There are pending operations. Quit without applying?",
                    "Quit",
                    true,
                )
            {
                continue;
            }
            return Ok(());
        }
        if btn.is_empty() || btn == "actions" {
            btn = "info".into();
        }
        match btn.as_str() {
            "device" => {
                if let Some(n) = select_disk(&mut app) {
                    app.disk_path = Some(n);
                    app.selected_value = None;
                }
            }
            "queue" => {
                show_queue(&app, &disk);
            }
            "undo" => {
                if let Some(pos) = app.pending.iter().rposition(|o| o.device == disk.path) {
                    app.pending.remove(pos);
                    show_queue(&app, &disk);
                } else {
                    message(
                        "Undo",
                        "No pending operations to undo for this device.",
                        "60%",
                    );
                }
            }
            "clear" => {
                if !app.ops_for(&disk.path).is_empty() {
                    if confirm(
                        "Clear operations",
                        "Clear all pending operations for this device?",
                        "Clear",
                        true,
                    ) {
                        app.pending.retain(|o| o.device != disk.path);
                        show_queue(&app, &disk);
                    }
                } else {
                    message(
                        "Clear operations",
                        "No pending operations for this device.",
                        "60%",
                    );
                }
            }
            "apply" => {
                apply_ops(&mut app, &disk);
            }
            "new" => action_new(&mut app, &disk, target_ref),
            "delete" => action_delete(&mut app, &disk, target_ref),
            "resize" => action_resize(&mut app, &disk, target_ref),
            "format" => action_format(&mut app, &disk, target_ref),
            "flags" => action_flags(&mut app, &disk),
            "label" => action_label(&mut app, &disk),
            "gpt" | "msdos" => action_mklabel(&mut app, &disk, &btn),
            "info" => action_info(&app, &disk, target_ref),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_disk() -> Disk {
        Disk {
            path: "/dev/nvme0n1".into(),
            model: "Test SSD".into(),
            size_bytes: 1024 * 1024 * 1024,
            transport: "nvme".into(),
            pttype: "gpt".into(),
            logical: 512,
            physical: 512,
            parts: vec![
                Partition {
                    num: Some(1),
                    path: Some("/dev/nvme0n1p1".into()),
                    _name: "EFI".into(),
                    start_mib: 1.0,
                    end_mib: 301.0,
                    size_bytes: 300 * 1024 * 1024,
                    fs: "fat32".into(),
                    label: String::new(),
                    flags: vec!["boot".into(), "esp".into()],
                    mounted: vec!["/boot".into()],
                    kind: "partition".into(),
                    partlabel: String::new(),
                },
                Partition {
                    num: None,
                    path: None,
                    _name: "unallocated".into(),
                    start_mib: 301.0,
                    end_mib: 1024.0,
                    size_bytes: 723 * 1024 * 1024,
                    fs: String::new(),
                    label: String::new(),
                    flags: vec![],
                    mounted: vec![],
                    kind: "free".into(),
                    partlabel: String::new(),
                },
            ],
        }
    }

    #[test]
    fn human_readable_sizes() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1024), "1.00 KiB");
        assert_eq!(human(300 * 1024 * 1024), "300.00 MiB");
        assert_eq!(human(1024 * 1024 * 1024), "1.00 GiB");
    }

    #[test]
    fn partition_paths() {
        assert_eq!(part_path_for("/dev/nvme0n1", 2), "/dev/nvme0n1p2");
        assert_eq!(part_path_for("/dev/mmcblk0", 1), "/dev/mmcblk0p1");
        assert_eq!(part_path_for("/dev/sda", 3), "/dev/sda3");
    }

    #[test]
    fn pending_view_formats_and_creates() {
        let disk = sample_disk();
        let mut app = App::default();
        app.pending.push(Op {
            kind: "format".into(),
            desc: "Format /dev/nvme0n1p1 as ext4".into(),
            device: disk.path.clone(),
            details: json!({"number": 1, "path": "/dev/nvme0n1p1", "fs": "ext4", "label": "BOOT"}),
        });
        app.pending.push(Op {
            kind: "new".into(), desc: "Create ext4 partition".into(),
            device: disk.path.clone(),
            details: json!({"start_mib": 310.0, "end_mib": 510.0, "fs": "ext4", "label": "DATA", "preview_number": 2}),
        });
        let view = app.apply_pending_view(&disk);
        let parts: Vec<&Partition> = view.iter().filter(|p| p.kind == "partition").collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].fs, "ext4");
        assert_eq!(parts[0].label, "BOOT");
        assert_eq!(parts[1].num, Some(2));
        assert_eq!(parts[1].path.as_deref(), Some("/dev/nvme0n1p2"));
        assert!((parts[1].size_bytes as f64 - 200.0 * 1024.0 * 1024.0).abs() < 1.0);
        // free space before and after the new partition
        assert_eq!(view.iter().filter(|p| p.kind == "free").count(), 2);
        assert_eq!(app.ops_for(&disk.path).len(), 2);
    }

    #[test]
    fn dialogs_validate_with_ratl() {
        let disk = sample_disk();
        let mut app = App::default();
        app.pending.push(Op {
            kind: "format".into(),
            desc: "Format /dev/nvme0n1p1 as ext4".into(),
            device: disk.path.clone(),
            details: json!({"number": 1, "path": "/dev/nvme0n1p1", "fs": "ext4", "label": ""}),
        });
        let dialogs = vec![
            main_dialog(&app, &disk),
            message_dialog(
                "Queued operation",
                "Pending queue:\n  1. Format /dev/nvme0n1p1 as ext4",
                "92%",
            ),
            confirm_dialog("Apply all operations", "Continue?", "Apply", true),
            // empty disk: ratl rejects an empty shape_graph, so a free piece must exist
            main_dialog(
                &App::default(),
                &Disk {
                    parts: vec![],
                    ..sample_disk()
                },
            ),
        ];
        for dialog in dialogs {
            let json = serde_json::to_vec(&dialog).unwrap();
            let mut child = match Command::new(ratl_bin())
                .args(["--validate", "--json", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
            {
                Ok(child) => child,
                Err(_) => return, // ratl not installed; skip non-interactive schema check
            };
            child.stdin.take().unwrap().write_all(&json).unwrap();
            let out = child.wait_with_output().unwrap();
            eprintln!("{}", String::from_utf8_lossy(&out.stdout).trim());
            assert!(
                out.status.success(),
                "ratl --validate failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn delete_number_resolves_by_location() {
        let mut disk = sample_disk();
        // Simulate the real case: after earlier queue ops, partition numbers shifted.
        disk.parts[0].num = Some(2);
        disk.parts[0].path = Some("/dev/nvme0n1p2".into());
        let start = disk.parts[0].start_mib;
        let end = disk.parts[0].end_mib;
        // queued delete targeted old #1 at same location -> must resolve to current #2
        assert_eq!(
            resolve_part_number(&disk, 1, Some(start), Some(end), None),
            2
        );
        // small parted rounding drift should still match
        assert_eq!(
            resolve_part_number(&disk, 1, Some(start + 0.01), Some(end - 0.01), None),
            2
        );
        // if location doesn't exist, fall back to requested number only when present
        assert_eq!(
            resolve_part_number(&disk, 2, Some(700.0), Some(900.0), None),
            2
        );
        // unknown location and unknown number => refuse (0)
        assert_eq!(
            resolve_part_number(&disk, 9, Some(700.0), Some(900.0), None),
            0
        );
    }
    #[test]
    fn free_space_is_a_graph_piece() {
        let disk = sample_disk();
        let mut app = App::default();
        let items = diagram_items(&app, &disk);
        let free: Vec<&Value> = items
            .iter()
            .filter(|i| {
                i.get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .starts_with("free:")
            })
            .collect();
        assert_eq!(free.len(), 1);
        assert!(free[0]["label"].as_str().unwrap().starts_with("free "));

        // deleting a partition creates a new free piece covering its old span
        app.pending.push(Op {
            kind: "delete".into(),
            desc: "Delete /dev/nvme0n1p1".into(),
            device: disk.path.clone(),
            details: json!({"number": 1, "path": "/dev/nvme0n1p1"}),
        });
        let items = diagram_items(&app, &disk);
        let free: Vec<&Value> = items
            .iter()
            .filter(|i| {
                i.get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .starts_with("free:")
            })
            .collect();
        assert_eq!(free.len(), 1);
        assert_eq!(free[0]["value"], "free:0.00:1024.00");

        // fully allocated or unreadable disk still yields at least one piece
        let empty = Disk {
            parts: vec![],
            ..sample_disk()
        };
        let items = diagram_items(&App::default(), &empty);
        assert_eq!(items.len(), 1);
        assert!(items[0]["label"].as_str().unwrap().starts_with("free "));
    }

    #[test]
    fn outcome_helpers_prefer_explicit_button_fields() {
        let outcome = json!({
            "action": "submit",
            "button": "__menu:actions:new",
            "button_id": "actions",
            "button_action": "submit",
            "menu_item": "new",
            "values": {}
        });
        assert_eq!(outcome_button_id(&outcome), "actions");
        assert_eq!(outcome_action(&outcome), "submit");
        assert_eq!(outcome_menu_item(&outcome).as_deref(), Some("new"));
        assert!(outcome_submitted(&outcome));

        let canceled = json!({
            "action": "cancel",
            "button": "cancel",
            "button_id": "cancel",
            "button_action": "cancel",
            "values": {}
        });
        assert_eq!(outcome_button_id(&canceled), "cancel");
        assert_eq!(outcome_action(&canceled), "cancel");
        assert!(!outcome_submitted(&canceled));

        let legacy = json!({"action": "submit", "button": "__menu:actions:queue"});
        assert_eq!(outcome_menu_item(&legacy).as_deref(), Some("queue"));
        assert_eq!(outcome_action(&legacy), "submit");
    }
}
