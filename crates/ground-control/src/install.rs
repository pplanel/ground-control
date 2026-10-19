//! `ground-control hooks install`: hooks the agents into Ground Control.
//!
//! For each agent found on this machine, it adds Ground Control's hook
//! next to whatever hooks are already there (workmux's, rtk's…), never
//! replacing one: Claude Code and Gemini CLI get entries in their
//! `settings.json`, Antigravity's CLI a named hook in its `hooks.json`,
//! pi an extension file. Running it again changes
//! nothing; a settings file is backed up before its first change.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Claude Code's steps, with the matcher each needs.
const CLAUDE: &[(&str, Option<&str>)] = &[
    ("SessionStart", Some("startup|resume|clear|fork")),
    ("UserPromptSubmit", None),
    ("PreToolUse", None),
    ("PostToolUse", None),
    ("Notification", Some("permission_prompt|elicitation_dialog")),
    ("Stop", None),
    ("SessionEnd", None),
    ("PermissionRequest", None),
    ("SubagentStart", None),
    ("SubagentStop", None),
];

/// Gemini CLI's steps, as workmux hooks them.
const GEMINI: &[(&str, Option<&str>)] = &[
    ("SessionStart", None),
    ("BeforeAgent", None),
    ("AfterTool", None),
    ("Notification", Some("ToolPermission")),
    ("AfterAgent", None),
    ("SessionEnd", None),
];

/// The pi extension, with the binary's path to fill in.
const PI_EXTENSION: &str = include_str!("../resources/pi-status.ts");

/// Installs the hooks for every agent found, running `binary`, and says
/// what it did, a line per change.
pub fn install(binary: &Path, claude_config: Option<PathBuf>) -> Vec<String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let bin = binary.display().to_string();
    let mut said = Vec::new();

    let claude = claude_config
        .or_else(|| std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from))
        .unwrap_or_else(|| home.join(".claude"));
    said.extend(hook_settings(
        &claude.join("settings.json"),
        CLAUDE,
        |event| {
            let _ = event;
            format!("{bin} hook claude")
        },
    ));

    let gemini = std::env::var_os("GEMINI_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".gemini"));
    if gemini.is_dir() {
        said.extend(hook_settings(
            &gemini.join("settings.json"),
            GEMINI,
            |event| format!("{bin} hook gemini {event}"),
        ));
    }

    // Antigravity's CLI: a named hook in its global customization root.
    let agy = home.join(".gemini/config");
    if agy.is_dir() {
        said.extend(hook_agy(&agy.join("hooks.json"), &bin));
    }

    let pi = std::env::var_os("PI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".pi/agent"));
    if pi.is_dir() {
        let path = pi.join("extensions/ground-control-status.ts");
        let wanted = PI_EXTENSION.replace("__GROUND_CONTROL__", &bin);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(wanted.as_str()) {
            let written = path
                .parent()
                .map(std::fs::create_dir_all)
                .transpose()
                .and_then(|_| std::fs::write(&path, wanted));
            said.push(match written {
                Ok(()) => format!("pi: wrote {}", path.display()),
                Err(err) => format!("pi: couldn't write {}: {err}", path.display()),
            });
        }
    }
    said
}

/// Antigravity's steps: flat lists of handlers, but tool steps grouped
/// under a matcher. `PreToolUse` is left out on purpose: there a hook
/// decides whether the tool may run, which reporting must never do.
const AGY_FLAT: &[&str] = &["SessionStart", "PreInvocation", "PostInvocation", "Stop"];

/// Sets the `ground-control` named hook in Antigravity's `hooks.json` at
/// `path`, keeping every other named hook.
fn hook_agy(path: &Path, bin: &str) -> Vec<String> {
    let mut hooks: Value = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}));
    let Some(named) = hooks.as_object_mut() else {
        return vec![format!("agy: {} isn't a JSON object", path.display())];
    };
    let handler = |event: &str| json!({ "type": "command", "command": format!("{bin} hook agy {event}"), "timeout": 5 });
    let mut ours = serde_json::Map::new();
    for event in AGY_FLAT {
        ours.insert((*event).into(), json!([handler(event)]));
    }
    ours.insert(
        "PostToolUse".into(),
        json!([{ "matcher": "*", "hooks": [handler("PostToolUse")] }]),
    );
    let ours = Value::Object(ours);
    if named.get("ground-control") == Some(&ours) {
        return Vec::new();
    }
    named.insert("ground-control".into(), ours);
    if path.exists() {
        let stamp = jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S");
        let backup = path.with_extension(format!("json.bak-{stamp}-ground-control"));
        let _ = std::fs::copy(path, backup);
    }
    let text = serde_json::to_string_pretty(&hooks).unwrap_or_default() + "\n";
    let partial = path.with_extension("json.ground-control");
    let written = std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, path));
    vec![match written {
        Ok(()) => format!("agy: hooked its steps in {}", path.display()),
        Err(err) => format!("agy: couldn't write {}: {err}", path.display()),
    }]
}

/// Adds a hook for each of `events` to the settings file at `path`, its
/// command from `command`, unless that exact command is already there.
fn hook_settings(
    path: &Path,
    events: &[(&str, Option<&str>)],
    command: impl Fn(&str) -> String,
) -> Vec<String> {
    let agent = path
        .parent()
        .and_then(Path::file_name)
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut settings: Value = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}));
    let Some(root) = settings.as_object_mut() else {
        return vec![format!("{agent}: {} isn't a JSON object", path.display())];
    };
    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        return vec![format!("{agent}: its \"hooks\" isn't an object")];
    };
    let mut added = Vec::new();
    for (event, matcher) in events {
        let command = command(event);
        let groups = hooks.entry(*event).or_insert_with(|| json!([]));
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        let present = groups.iter().any(|group| {
            group["hooks"]
                .as_array()
                .is_some_and(|hs| hs.iter().any(|h| h["command"] == command.as_str()))
        });
        if present {
            continue;
        }
        let mut hook = json!({ "type": "command", "command": command });
        // Asking the app may wait for you; past this, Claude Code asks.
        if *event == "PermissionRequest" {
            hook["timeout"] = json!(60);
        }
        let mut group = json!({ "hooks": [hook] });
        if let Some(matcher) = matcher {
            group["matcher"] = json!(matcher);
        }
        groups.push(group);
        added.push(*event);
    }
    if added.is_empty() {
        return Vec::new();
    }
    if path.exists() {
        let stamp = jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S");
        let backup = path.with_extension(format!("json.bak-{stamp}-ground-control"));
        if std::fs::copy(path, &backup).is_err() {
            return vec![format!("{agent}: couldn't back up {}", path.display())];
        }
    }
    let text = serde_json::to_string_pretty(&settings).unwrap_or_default() + "\n";
    let partial = path.with_extension("json.ground-control");
    let written = std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, path));
    vec![match written {
        Ok(()) => format!("{agent}: hooked {} in {}", added.join(", "), path.display()),
        Err(err) => format!("{agent}: couldn't write {}: {err}", path.display()),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_join_the_ones_there_once() {
        let dir = std::env::temp_dir().join(format!("gc-install-{}", std::process::id()));
        let config = dir.join(".claude");
        std::fs::create_dir_all(&config).unwrap();
        let settings = config.join("settings.json");
        std::fs::write(
            &settings,
            r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"workmux set-window-status done"}]}]}}"#,
        )
        .unwrap();
        let first = hook_settings(&settings, CLAUDE, |_| "/bin/gc hook claude".into());
        assert_eq!(first.len(), 1, "{first:?}");
        let again = hook_settings(&settings, CLAUDE, |_| "/bin/gc hook claude".into());
        assert!(again.is_empty(), "nothing to do the second time");
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(value["model"], "opus", "the rest is kept");
        let stop = value["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2, "workmux's hook stays, ours joins it");
        assert_eq!(
            value["hooks"]["Notification"][0]["matcher"],
            "permission_prompt|elicitation_dialog"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
