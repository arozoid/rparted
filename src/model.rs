use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub struct Partition {
    pub num: Option<u32>,
    pub path: Option<String>,
    pub _name: String,
    pub start_mib: f64,
    pub end_mib: f64,
    pub size_bytes: u64,
    pub fs: String,
    pub label: String,
    pub flags: Vec<String>,
    pub mounted: Vec<String>,
    pub kind: String,
    pub partlabel: String,
}

#[derive(Clone, Debug)]
pub struct Disk {
    pub path: String,
    pub model: String,
    pub size_bytes: u64,
    pub transport: String,
    pub pttype: String,
    pub logical: u64,
    pub physical: u64,
    pub parts: Vec<Partition>,
}

#[derive(Clone, Debug)]
pub struct Op {
    pub kind: String,
    pub desc: String,
    pub device: String,
    pub details: Value,
}

#[derive(Default)]
pub struct App {
    pub disk_path: Option<String>,
    pub selected_value: Option<String>,
    pub pending: Vec<Op>,
}

impl App {
    pub fn ops_for(&self, path: &str) -> Vec<&Op> {
        self.pending.iter().filter(|o| o.device == path).collect()
    }

    /// Apply queued operations to an in-memory view and recompute free space
    /// so unallocated regions are always distinct pieces in the graph/table.
    pub fn apply_pending_view(&self, disk: &Disk) -> Vec<Partition> {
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

pub fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

pub fn free_piece(start_mib: f64, end_mib: f64) -> Partition {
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

pub fn human(bytes: u64) -> String {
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

pub fn part_path_for(disk: &str, num: u32) -> String {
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

pub fn color_for(fs: &str, pending: bool) -> &'static str {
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

pub fn target_value(p: &Partition) -> String {
    if p.kind == "free" {
        format!("free:{:.2}:{:.2}", p.start_mib, p.end_mib)
    } else {
        format!("part:{}", p.num.unwrap_or(0))
    }
}

pub fn selected_target(r: &Value) -> (String, Value) {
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
    ("none".into(), Value::Null)
}

pub fn find_part(disk: &Disk, num: u32) -> Option<&Partition> {
    disk.parts
        .iter()
        .find(|p| p.kind == "partition" && p.num == Some(num))
}

pub fn resolve_part_number(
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample_disk() -> Disk {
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
    fn resolve_part_number_falls_back_to_path_hint() {
        let mut disk = sample_disk();
        disk.parts[0].num = Some(3);
        disk.parts[0].path = Some("/dev/nvme0n1p3".into());
        assert_eq!(
            resolve_part_number(&disk, 1, None, None, Some("/dev/nvme0n1p3")),
            3
        );
        assert_eq!(
            resolve_part_number(&disk, 3, None, None, Some("/dev/nvme0n1p9")),
            3
        );
        assert_eq!(
            resolve_part_number(&disk, 1, None, None, Some("/dev/nvme0n1p9")),
            0
        );
    }
}
