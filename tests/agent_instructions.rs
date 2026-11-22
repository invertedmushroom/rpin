use std::{fs, path::Path};

#[test]
fn agent_instruction_links_resolve() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut missing = Vec::new();
    check_links(root, Path::new("AGENTS.md"), &mut missing);
    for entry in fs::read_dir(root.join(".agents/skills")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            let path = Path::new(".agents/skills")
                .join(entry.file_name())
                .join("SKILL.md");
            check_links(root, &path, &mut missing);
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

fn check_links(root: &Path, document: &Path, missing: &mut Vec<String>) {
    let source = fs::read_to_string(root.join(document))
        .unwrap_or_else(|e| panic!("{}: {e}", document.display()));
    let base = root.join(document.parent().unwrap());
    let mut in_example = false;
    for (index, line) in source.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            in_example = !in_example;
            continue;
        }
        if in_example {
            continue;
        }
        for link in line.split("](").skip(1) {
            let (target, _) = link.split_once(')').expect("unterminated instruction link");
            let path = target.split('#').next().unwrap_or_default();
            if !path.is_empty() && !path.contains("://") && !base.join(path).exists() {
                missing.push(format!(
                    "{}:{} links to {path}",
                    document.display(),
                    index + 1
                ));
            }
        }
    }
}
