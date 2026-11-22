//! Git revision verification (`@<commit-oid>`) inside registered storage roots.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::registry::{
    RpinError, canonicalize_clean, compute_bytes_sha256, compute_file_sha256,
    relative_components_within,
};

fn run_git_command(dir: &Path, args: &[&str]) -> Result<std::process::Output, RpinError> {
    let mut cmd = Command::new("git");
    crate::hide_console_window(cmd.arg("-C").arg(dir).args(args))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke git: {e}")))
}

fn locate_enclosing_git_repo(
    canonical_root: &Path,
    target_file: &Path,
) -> Result<(PathBuf, String), RpinError> {
    let parent_dir = target_file
        .parent()
        .ok_or_else(|| RpinError::missing_file("target file has no parent directory"))?;
    let toplevel_out = run_git_command(parent_dir, &["rev-parse", "--show-toplevel"])?;
    if !toplevel_out.status.success() {
        return Err(RpinError::missing_file(format!(
            "file '{}' is not inside a git repository",
            target_file.display()
        )));
    }
    let toplevel_str = String::from_utf8_lossy(&toplevel_out.stdout)
        .trim()
        .to_owned();
    let canonical_repo = canonicalize_clean(Path::new(&toplevel_str)).map_err(|e| {
        RpinError::missing_file(format!("failed to canonicalize git repository root: {e}"))
    })?;
    if relative_components_within(&canonical_repo, canonical_root).is_none() {
        return Err(RpinError::missing_file(
            "enclosing git repository is outside the asset's storage root",
        ));
    }
    let repo_rel_parts = relative_components_within(target_file, &canonical_repo)
        .ok_or_else(|| RpinError::missing_file("target file escapes its git repository root"))?;
    if repo_rel_parts.is_empty() {
        return Err(RpinError::invalid(
            "git target cannot be the repository root",
        ));
    }
    Ok((canonical_repo, repo_rel_parts.join("/")))
}

pub(crate) fn resolve_git_head(
    canonical_root: &Path,
    target_file: &Path,
) -> Result<String, RpinError> {
    let (canonical_repo, _) = locate_enclosing_git_repo(canonical_root, target_file)?;
    let output = run_git_command(&canonical_repo, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    if !output.status.success() {
        return Err(RpinError::missing_file("git repository has no HEAD commit"));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase())
}

pub(crate) fn verify_git_revision(
    canonical_root: &Path,
    target_file: &Path,
    rev_prefix: &str,
) -> Result<(String, String, u64), RpinError> {
    let normalized_prefix = rev_prefix.to_ascii_lowercase();
    if !(7..=64).contains(&normalized_prefix.len())
        || !normalized_prefix.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(RpinError::invalid(
            "git revision must be 7 to 64 hexadecimal characters",
        ));
    }

    let (canonical_repo, repo_rel_path) = locate_enclosing_git_repo(canonical_root, target_file)?;

    // Expand the hex prefix strictly against object IDs (never branches or tags).
    let disambig_arg = format!("--disambiguate={normalized_prefix}");
    let disambig_out = run_git_command(&canonical_repo, &["rev-parse", &disambig_arg])?;
    if !disambig_out.status.success() {
        return Err(RpinError::missing_file(format!(
            "git revision '{normalized_prefix}' could not be queried"
        )));
    }

    let candidates: Vec<String> = String::from_utf8_lossy(&disambig_out.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();

    let mut matching_commits = Vec::new();
    for oid in candidates {
        if !oid.starts_with(&normalized_prefix) {
            continue;
        }
        let type_out = run_git_command(&canonical_repo, &["cat-file", "-t", &oid])?;
        if type_out.status.success() && String::from_utf8_lossy(&type_out.stdout).trim() == "commit"
        {
            matching_commits.push(oid);
        }
    }

    let full_commit = match matching_commits.as_slice() {
        [] => {
            return Err(RpinError::missing_file(format!(
                "git commit '{normalized_prefix}' not found in repository"
            )));
        }
        [single] => single.clone(),
        _ => {
            return Err(RpinError::invalid(format!(
                "ambiguous git revision prefix '{normalized_prefix}' ({} matching commits)",
                matching_commits.len()
            )));
        }
    };

    let object_spec = format!("{full_commit}:{repo_rel_path}");
    let type_out = run_git_command(&canonical_repo, &["cat-file", "-t", &object_spec])?;
    if !type_out.status.success() || String::from_utf8_lossy(&type_out.stdout).trim() != "blob" {
        return Err(RpinError::missing_file(format!(
            "'{repo_rel_path}' does not exist as a file in git commit {full_commit}"
        )));
    }

    let blob_out = run_git_command(&canonical_repo, &["cat-file", "blob", &object_spec])?;
    if !blob_out.status.success() {
        return Err(RpinError::missing_file(format!(
            "failed to read git blob '{object_spec}'"
        )));
    }

    let blob_sha = compute_bytes_sha256(&blob_out.stdout);
    let blob_size = u64::try_from(blob_out.stdout.len()).unwrap_or(0);

    let (disk_sha, disk_size) = compute_file_sha256(target_file)?;
    if disk_sha != blob_sha || disk_size != blob_size {
        return Err(RpinError::missing_file(format!(
            "working tree file '{repo_rel_path}' does not match pinned git commit {full_commit}"
        )));
    }

    Ok((full_commit, blob_sha, blob_size))
}
