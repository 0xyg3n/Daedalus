//! Opt-in Herdr pane labels. Labels are display data, never routing evidence.
use crate::{
    adapters::{pane_observations, terminal_actions::Action, terminals::Terminals},
    core::layouts,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::PathBuf,
};

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Policy {
    version: u32,
    enabled: bool,
    sessions: BTreeSet<String>,
    excluded_panes: BTreeSet<String>,
    preserve_panes: BTreeSet<String>,
    manage_existing: bool,
    rename_tabs: bool,
    model_names: BTreeMap<String, String>,
}

fn capitalized(s: &str) -> String {
    let mut name = s.to_owned();
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

fn name(p: &Value, policy: &Policy, record: &mut Value) -> Option<String> {
    let id = p["pane_id"].as_str()?;
    let session = p["session"].as_str()?;
    let old = p["label"].as_str().unwrap_or_default();
    if p["backend"] != "herdr"
        || !policy.enabled
        || !policy.sessions.contains(session)
        || policy.excluded_panes.contains(id)
        || policy.preserve_panes.contains(id)
        || pane_observations::conflicted(p)
        || (!policy.manage_existing && !old.is_empty() && record["desired"] != old)
    {
        return None;
    }
    let display = &p["foreground_display"];
    let harness = p["agent"].as_str().filter(|s| !s.is_empty());
    let prefix = format!("{id} · ");
    let previous = record["desired"].as_str().unwrap_or_default();
    // A missed process observation must not erase a verified title.
    if harness.is_some() && !display.is_object() && old.starts_with(&prefix) {
        return None;
    }
    let parts: Vec<_> = old.split(" · ").collect();
    let generated = parts.len() == 4
        && parts[0] == id
        && (parts[2].eq_ignore_ascii_case(harness.unwrap_or("Terminal"))
            || parts[1] == "identity unassigned"
            || parts[3] == "model unreported");
    if !old.is_empty() && old != id && old != previous && !generated {
        record["custom"] = json!(old.strip_prefix(&prefix).unwrap_or(old));
    }
    let who = record["custom"]
        .as_str()
        .map(String::from)
        .or_else(|| display["agent"].as_str().map(capitalized))
        .or_else(|| display["profile"].as_str().map(|s| format!("@{s}")))
        .unwrap_or_else(|| "—".into());
    let tool = capitalized(harness.unwrap_or("Terminal"));
    let pretty = |m: &str| {
        policy
            .model_names
            .get(m)
            .cloned()
            .unwrap_or_else(|| m.into())
    };
    let model = display["model"]
        .as_str()
        .map(pretty)
        .or_else(|| {
            display["default_model"]
                .as_str()
                .map(|m| format!("{} (default)", pretty(m)))
        })
        .unwrap_or_else(|| "—".into());
    let title = format!("{prefix}{who} · {tool} · {model}");
    (!title.chars().any(char::is_control)).then_some(title)
}

pub fn run(args: &[String], output: &mut impl Write) -> Result<(), String> {
    let mut apply = false;
    let mut dir = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                return writeln!(
                    output,
                    "Usage: daedalus armonia names --config-dir ABS [--apply]"
                )
                .map_err(|e| e.to_string());
            }
            "--config-dir" if dir.is_none() => {
                dir = Some(PathBuf::from(args.next().ok_or("Missing directory")?))
            }
            "--apply" if !apply => apply = true,
            _ => return Err("Invalid option for armonia names".into()),
        }
    }
    let dir = dir
        .filter(|p| p.is_absolute())
        .ok_or("Supply --config-dir ABS")?;
    let policy: Policy = serde_json::from_slice(
        &layouts::read_private(&dir.join("armonia-names.json"))?
            .ok_or("Missing armonia-names.json")?,
    )
    .map_err(|_| "Invalid naming policy")?;
    if policy.version != 1 || policy.rename_tabs {
        return Err("Expected version 1 pane-only naming policy".into());
    }
    if !policy.enabled || policy.sessions.is_empty() {
        return writeln!(output, "{}", json!({"changes":[]})).map_err(|e| e.to_string());
    }
    let path = dir.join("armonia-title-format.json");
    let mut records: BTreeMap<String, Value> = layouts::read_private(&path)?
        .map(|b| serde_json::from_slice(&b))
        .transpose()
        .map_err(|_| "Invalid naming state")?
        .unwrap_or_default();
    let (config, snapshot) = super::inventory::snapshot(&dir)?;
    let adapter = Terminals::default().configured(&config.runtime)?;
    let mut changes = Vec::new();
    let mut dirty = false;
    for pane in snapshot["panes"].as_array().ok_or("Missing panes")? {
        let Some(terminal) = pane["terminal_id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(session) = pane["session"].as_str() else {
            continue;
        };
        let key = format!("{session}/{terminal}");
        let mut record = records
            .get(&key)
            .cloned()
            .unwrap_or_else(|| json!({"before":pane["label"]}));
        if !record.is_object() {
            return Err("Invalid title record".into());
        }
        let Some(title) = name(pane, &policy, &mut record) else {
            continue;
        };
        // Herdr can briefly lose the foreground agent during a refresh.
        // Confirm an agent-to-shell transition in two successive passes.
        let missing = pane["agent"].as_str().is_none_or(str::is_empty)
            && record["desired"].is_string()
            && record["desired"] == pane["label"]
            && pane["label"] != title;
        if missing && record["missing"] != true {
            record["missing"] = json!(true);
            records.insert(key, record);
            dirty = true;
            continue;
        }
        record.as_object_mut().unwrap().remove("missing");
        let state = if pane["label"] == title {
            "current"
        } else if !apply {
            "preview"
        } else {
            let current = adapter.verify_generation(pane)?;
            if current["label"] != pane["label"] || current["agent"] != pane["agent"] {
                continue;
            }
            adapter.action(&current, Action::Rename(title.clone()))?;
            if adapter.verify_generation(&current)?["label"] != title {
                return Err("Pane rename unconfirmed".into());
            }
            "updated"
        };
        record["desired"] = json!(title);
        if records.get(&key) != Some(&record) {
            records.insert(key, record);
            dirty = true;
        }
        let mut change = json!({"session":session,"pane":pane["pane_id"],"state":state});
        if !apply {
            change["desired"] = json!(title);
        }
        changes.push(change);
    }
    if apply && dirty {
        layouts::write_private(
            &path,
            &serde_json::to_vec_pretty(&records).map_err(|e| e.to_string())?,
        )?
    }
    writeln!(
        output,
        "{}",
        json!({"changes":changes,"errors":snapshot["errors"]})
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_names_use_the_pane_id_once_and_follow_the_observed_model() {
        let mut policy = Policy {
            enabled: true,
            manage_existing: true,
            sessions: BTreeSet::from(["example".into()]),
            ..Default::default()
        };
        policy.model_names.insert("small".into(), "Small".into());
        let mut p = json!({"backend":"herdr","session":"example","pane_id":"w1:p1","agent":"claude","foreground_display":{"agent":"blue","model":"small"}});
        let mut record = json!({});
        let first = name(&p, &policy, &mut record).unwrap();
        assert_eq!(first, "w1:p1 · Blue · Claude · Small");
        p["label"] = json!(first);
        record["desired"] = json!(first);
        assert_eq!(name(&p, &policy, &mut record).unwrap(), first);
        p["foreground_display"]["model"] = json!("new");
        assert_eq!(
            name(&p, &policy, &mut record).unwrap(),
            "w1:p1 · Blue · Claude · new"
        );
        p["foreground_display"] = Value::Null;
        assert!(name(&p, &policy, &mut record).is_none());
        p["label"] = json!("work");
        p["agent"] = Value::Null;
        assert_eq!(
            name(&p, &policy, &mut record).unwrap(),
            "w1:p1 · work · Terminal · —"
        );
        policy.preserve_panes.insert("w1:p1".into());
        assert!(name(&p, &policy, &mut record).is_none());
    }
}
