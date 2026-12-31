use crate::disk::{detect_last_partnum, parse_parted};
use crate::model::{Op, part_path_for, resolve_part_number};
use crate::sys::{have, run_cmd};

/// Build the argv for formatting a partition, or `Ok(None)` for unformatted.
pub fn mkfs_argv(path: &str, fs: &str, label: &str) -> Result<Option<Vec<String>>, String> {
    let push_label = |a: &mut Vec<String>, flag: &str, value: String| {
        if !value.is_empty() {
            a.push(flag.into());
            a.push(value);
        }
    };
    let args: Vec<String> = match fs {
        "ext4" | "ext3" | "ext2" => {
            let mut a = vec![format!("mkfs.{fs}"), "-F".into()];
            push_label(&mut a, "-L", label.to_string());
            a.push(path.into());
            a
        }
        "btrfs" | "xfs" => {
            let mut a = vec![format!("mkfs.{fs}"), "-f".into()];
            push_label(&mut a, "-L", label.to_string());
            a.push(path.into());
            a
        }
        "f2fs" => {
            let mut a = vec!["mkfs.f2fs".into(), "-f".into()];
            push_label(&mut a, "-l", label.to_string());
            a.push(path.into());
            a
        }
        "ntfs" => {
            let mut a = vec!["mkfs.ntfs".into(), "-F".into()];
            push_label(&mut a, "-L", label.to_string());
            a.push(path.into());
            a
        }
        "fat32" => {
            let mut a = vec!["mkfs.vfat".into(), "-F".into(), "32".into()];
            push_label(&mut a, "-n", label.chars().take(11).collect());
            a.push(path.into());
            a
        }
        "exfat" => {
            let mut a = vec!["mkfs.exfat".into()];
            push_label(&mut a, "-n", label.to_string());
            a.push(path.into());
            a
        }
        "linux-swap" => {
            let mut a = vec!["mkswap".into()];
            push_label(&mut a, "-L", label.to_string());
            a.push(path.into());
            a
        }
        "unformatted" | "" => return Ok(None),
        _ => return Err(format!("Unsupported filesystem: {fs}")),
    };
    Ok(Some(args))
}

fn mkfs_cmd(path: &str, fs: &str, label: &str) -> (i32, String) {
    let args = match mkfs_argv(path, fs, label) {
        Ok(Some(args)) => args,
        Ok(None) => {
            return (
                0,
                format!("No filesystem created for {path} (unformatted)."),
            );
        }
        Err(msg) => return (1, msg),
    };
    if !have(&args[0]) {
        return (127, format!("Missing tool: {}", args[0]));
    }
    run_cmd(&args, true, None)
}

pub fn apply_one(op: &Op) -> (i32, String) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mkfs_argv_labels_and_flags() {
        let ext4 = mkfs_argv("/dev/sda1", "ext4", "DATA").unwrap().unwrap();
        assert_eq!(ext4, vec!["mkfs.ext4", "-F", "-L", "DATA", "/dev/sda1"]);

        let f2fs = mkfs_argv("/dev/sda1", "f2fs", "DATA").unwrap().unwrap();
        assert!(f2fs.contains(&"-l".to_string()));

        let fat = mkfs_argv("/dev/sda1", "fat32", "VERYLONGFATLABEL")
            .unwrap()
            .unwrap();
        let pos = fat.iter().position(|x| x == "-n").unwrap();
        assert_eq!(fat[pos + 1], "VERYLONGFAT");

        assert!(mkfs_argv("/dev/sda1", "unformatted", "").unwrap().is_none());
        assert!(mkfs_argv("/dev/sda1", "zfs", "").is_err());
    }
}
