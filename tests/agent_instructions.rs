use std::path::Path;

#[test]
fn agent_instruction_links_resolve() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut missing = Vec::new();
    for (index, line) in include_str!("../AGENTS.md").lines().enumerate() {
        for link in line.split("](").skip(1) {
            let (target, _) = link.split_once(')').expect("unterminated instruction link");
            let path = target.split('#').next().unwrap_or_default();
            if !path.is_empty() && !path.contains("://") && !root.join(path).exists() {
                missing.push(format!("AGENTS.md:{} links to {path}", index + 1));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}
