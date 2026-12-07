//! Hält das Claude-Code-Plugin (`plugin/`) in Gleichschritt mit dem Binary.
//! Wird übersprungen, wenn das Verzeichnis fehlt (z. B. im veröffentlichten Crate).

use std::fs;
use std::path::PathBuf;

use macfly_core::skill::render_agent_skill_markdown;
use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_json(path: PathBuf) -> Value {
    let raw = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{} is not JSON: {e}", path.display()))
}

#[test]
fn plugin_skill_matches_the_binary() {
    let skill = repo_root().join("plugin/skills/macfly/SKILL.md");
    if !skill.exists() {
        return;
    }
    let on_disk = fs::read_to_string(&skill).unwrap();
    assert_eq!(
        on_disk,
        render_agent_skill_markdown("default"),
        "plugin/skills/macfly/SKILL.md is stale; regenerate with `macfly skill export --output plugin/skills/macfly`"
    );
}

#[test]
fn plugin_manifest_version_matches_the_crate() {
    let manifest = repo_root().join("plugin/.claude-plugin/plugin.json");
    if !manifest.exists() {
        return;
    }
    let v = read_json(manifest);
    assert_eq!(v["name"], "macfly");
    assert_eq!(
        v["version"],
        env!("CARGO_PKG_VERSION"),
        "plugin.json version must follow the crate version (bump it in the release commit)"
    );
}

#[test]
fn plugin_config_files_are_valid() {
    let root = repo_root();
    if !root.join("plugin").exists() {
        return;
    }
    let mp = read_json(root.join(".claude-plugin/marketplace.json"));
    assert_eq!(mp["plugins"][0]["name"], "macfly");
    assert_eq!(mp["plugins"][0]["source"], "./plugin");
    let mcp = read_json(root.join("plugin/.mcp.json"));
    assert_eq!(mcp["mcpServers"]["macfly"]["command"], "macfly");
    assert_eq!(mcp["mcpServers"]["macfly"]["args"][0], "mcp");
    read_json(root.join("plugin/hooks/hooks.json"));

    let dir = root.join("plugin/commands");
    let mut n = 0;
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("---\ndescription: "),
            "{} needs a frontmatter description",
            path.display()
        );
        n += 1;
    }
    assert!(n >= 3, "expected at least 3 commands");
}
