use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::model::{Disk, Partition, human, part_path_for};
use crate::sys::run_cmd;

pub fn parse_parted(device: &str) -> Result<Disk> {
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
    let mut disk = parse_parted_output(device, &out);
    enrich_lsblk(&mut disk);
    disk.parts.sort_by(|a, b| {
        a.start_mib
            .partial_cmp(&b.start_mib)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(disk)
}

/// Parse `parted -sm ... unit B print free` output (without lsblk enrichment).
pub fn parse_parted_output(device: &str, out: &str) -> Disk {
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
    disk.parts.sort_by(|a, b| {
        a.start_mib
            .partial_cmp(&b.start_mib)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    disk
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

pub fn list_disks() -> Vec<Value> {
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

pub fn disk_label(d: &Value) -> String {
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

pub fn detect_last_partnum(device: &str) -> Option<u32> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_parted_machine_output() {
        let out = "BYT;\n\
                   /dev/nvme0n1:1073741824B:nvme:512:512:gpt:Test SSD:;\n\
                   1:1048576B:315621375B:314572800B:fat32::boot, esp;\n\
                   :315623425B:1073741823B:758118400B:free;\n";
        let disk = parse_parted_output("/dev/nvme0n1", out);
        assert_eq!(disk.pttype, "gpt");
        assert_eq!(disk.model, "Test SSD");
        assert_eq!(disk.size_bytes, 1073741824);
        assert_eq!(disk.parts.len(), 2);
        assert_eq!(disk.parts[0].num, Some(1));
        assert_eq!(disk.parts[0].path.as_deref(), Some("/dev/nvme0n1p1"));
        assert_eq!(
            disk.parts[0].flags,
            vec!["boot".to_string(), "esp".to_string()]
        );
        assert_eq!(disk.parts[1].kind, "free");
        assert_eq!(disk.parts[1].num, None);
    }
}
