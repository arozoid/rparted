use serde_json::{Value, json};

use crate::disk::{disk_label, list_disks};
use crate::model::{App, Disk, Op, Partition, find_part, human, selected_target};
use crate::ops::apply_one;
use crate::sys::{have, run_cmd};
use crate::ui::{
    confirm, message, outcome_action, outcome_button_id, outcome_menu_item, outcome_submitted,
    ratl_run,
};

pub fn select_disk(app: &mut App) -> Option<String> {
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

pub fn show_queue(app: &App, disk: &Disk) {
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

pub fn action_info(_app: &App, disk: &Disk, target: (&str, &Value)) {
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

pub fn action_new(app: &mut App, disk: &Disk, target: (&str, &Value)) {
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

pub fn action_delete(app: &mut App, disk: &Disk, target: (&str, &Value)) {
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

pub fn action_format(app: &mut App, disk: &Disk, target: (&str, &Value)) {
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

pub fn action_resize(app: &mut App, disk: &Disk, target: (&str, &Value)) {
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

pub fn action_flags(app: &mut App, disk: &Disk) {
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

pub fn action_label(app: &mut App, disk: &Disk) {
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

pub fn action_mklabel(app: &mut App, disk: &Disk, pttype: &str) {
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

pub fn apply_ops(app: &mut App, disk: &Disk) {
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

/// Handle a non-quit outcome from the main screen. Returns false when the main loop should exit.
pub fn handle_main_outcome(app: &mut App, disk: &Disk, r: &serde_json::Value) -> bool {
    let action = outcome_action(r);
    let mut btn = outcome_menu_item(r).unwrap_or_else(|| outcome_button_id(r));
    let target = selected_target(r);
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
            return true;
        }
        return false;
    }
    if btn.is_empty() || btn == "actions" {
        btn = "info".into();
    }
    match btn.as_str() {
        "device" => {
            if let Some(n) = select_disk(app) {
                app.disk_path = Some(n);
                app.selected_value = None;
            }
        }
        "queue" => {
            show_queue(app, disk);
        }
        "undo" => {
            if let Some(pos) = app.pending.iter().rposition(|o| o.device == disk.path) {
                app.pending.remove(pos);
                show_queue(app, disk);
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
                    show_queue(app, disk);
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
            apply_ops(app, disk);
        }
        "new" => action_new(app, disk, target_ref),
        "delete" => action_delete(app, disk, target_ref),
        "resize" => action_resize(app, disk, target_ref),
        "format" => action_format(app, disk, target_ref),
        "flags" => action_flags(app, disk),
        "label" => action_label(app, disk),
        "gpt" | "msdos" => action_mklabel(app, disk, &btn),
        "info" => action_info(app, disk, target_ref),
        _ => {}
    }
    true
}
