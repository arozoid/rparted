use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::model::{App, Disk, color_for, free_piece, human, mib, target_value};

pub fn ratl_bin() -> String {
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

pub fn ratl_run(mut dialog: Value) -> Option<Value> {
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
pub fn outcome_button_id(r: &Value) -> String {
    r.get("button_id")
        .or_else(|| r.get("button"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// Action that finished the dialog, preferring ratl's explicit button_action.
pub fn outcome_action(r: &Value) -> String {
    r.get("button_action")
        .or_else(|| r.get("action"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// Value of a dropdown menu item, with a fallback for the legacy `__menu:` name.
pub fn outcome_menu_item(r: &Value) -> Option<String> {
    if let Some(item) = r.get("menu_item").and_then(|x| x.as_str()) {
        return Some(item.to_string());
    }
    let button = r.get("button").and_then(|x| x.as_str())?;
    let rest = button.strip_prefix("__menu:")?;
    rest.split_once(':').map(|(_, item)| item.to_owned())
}

pub fn outcome_submitted(r: &Value) -> bool {
    outcome_action(r) == "submit"
}

pub fn message_dialog(title: &str, text: &str, width: &str) -> Value {
    json!({"title":title,"width":width,"min_width":48,"max_width":120,"padding":0,
        "children":[{"type":"label","text":text}],
        "buttons":[{"id":"ok","label":"OK","action":"submit","kind":"primary"}]})
}

pub fn message(title: &str, text: &str, width: &str) {
    let _ = ratl_run(message_dialog(title, text, width));
}

pub fn confirm_dialog(title: &str, text: &str, ok_label: &str, danger: bool) -> Value {
    json!({"title":title,"width":"72%","min_width":52,"max_width":110,"padding":0,
        "children":[{"type":"label","text":text}],
        "buttons":[{"id":"cancel","label":"Cancel","action":"cancel"},{"id":"ok","label":ok_label,"action":"submit","kind": if danger {"danger"} else {"primary"}}]})
}

pub fn confirm(title: &str, text: &str, ok_label: &str, danger: bool) -> bool {
    let Some(r) = ratl_run(confirm_dialog(title, text, ok_label, danger)) else {
        return false;
    };
    outcome_submitted(&r) && outcome_button_id(&r) == "ok"
}

pub fn diagram_items(app: &App, disk: &Disk) -> Vec<Value> {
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

pub fn main_dialog(app: &App, disk: &Disk) -> Value {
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

pub fn main_screen(app: &App, disk: &Disk) -> Option<Value> {
    ratl_run(main_dialog(app, disk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Op;
    use crate::model::tests::sample_disk;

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
