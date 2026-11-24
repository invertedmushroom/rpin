//! Git revision verification (`@<commit-oid>`) inside registered storage roots.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::reference::Fragment;
use crate::registry::{
    RpinError, VerificationResolution, VerificationState, canonicalize_clean, compute_bytes_sha256,
    compute_file_sha256, relative_components_within, validate_file_fragment, validate_line_reader,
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

struct GitBlob {
    repository: PathBuf,
    relative_path: String,
    commit: String,
    bytes: Vec<u8>,
}

impl GitBlob {
    fn allows_checkout_eol_change(&self) -> Result<bool, RpinError> {
        let output = run_git_command(
            &self.repository,
            &["check-attr", "-z", "text", "--", &self.relative_path],
        )?;
        if !output.status.success() {
            return Err(RpinError::missing_file(format!(
                "failed to read Git text attribute for '{}'",
                self.relative_path
            )));
        }
        // With -z Git emits path, attribute and value, each terminated by NUL.
        let value = output.stdout.rsplit(|&b| b == 0).nth(1);
        Ok(match value {
            Some(b"set") => true,
            Some(b"auto" | b"unspecified") => std::str::from_utf8(&self.bytes).is_ok(),
            _ => false,
        })
    }

    fn mismatch(&self, file: &Path) -> RpinError {
        RpinError::missing_file(format!(
            "working tree file '{}' does not match pinned git commit {}",
            file.display(),
            self.commit
        ))
    }
}

fn read_git_blob(
    canonical_root: &Path,
    target_file: &Path,
    rev_prefix: &str,
) -> Result<GitBlob, RpinError> {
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

    Ok(GitBlob {
        repository: canonical_repo,
        relative_path: repo_rel_path,
        commit: full_commit,
        bytes: blob_out.stdout,
    })
}

fn verify_working_copy(
    target_file: &Path,
    blob: &GitBlob,
    blob_sha: &str,
) -> Result<(), RpinError> {
    let (disk_sha, disk_size) = compute_file_sha256(target_file)?;
    if disk_sha != blob_sha || disk_size != blob.bytes.len() as u64 {
        return Err(blob.mismatch(target_file));
    }
    Ok(())
}

fn line_content(line: &[u8]) -> (&[u8], bool) {
    match line.strip_suffix(b"\n") {
        Some(body) => (body.strip_suffix(b"\r").unwrap_or(body), true),
        None => (line, false),
    }
}

fn verify_text_checkout(file: &Path, blob: &GitBlob) -> Result<(String, u64), RpinError> {
    let read_error =
        |e| RpinError::missing_file(format!("error reading '{}': {e}", file.display()));
    let mut reader = BufReader::new(File::open(file).map_err(read_error)?);
    let mut line = Vec::new();
    let mut sha = Sha256::new();
    let mut size = 0;
    let mut changed_endings = false;
    for committed in blob.bytes.split_inclusive(|&byte| byte == b'\n') {
        line.clear();
        // A corresponding checkout line can grow by at most one CR.
        reader
            .by_ref()
            .take(committed.len() as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(read_error)?;
        if line != committed {
            if line_content(&line) != line_content(committed) {
                return Err(blob.mismatch(file));
            }
            changed_endings = true;
        }
        sha.update(&line);
        size += line.len() as u64;
    }
    if !reader.fill_buf().map_err(read_error)?.is_empty() {
        return Err(blob.mismatch(file));
    }
    if changed_endings && !blob.allows_checkout_eol_change()? {
        return Err(blob.mismatch(file));
    }
    Ok((format!("{:x}", sha.finalize()), size))
}

/// Verify the pin and return its commit ID plus the raw working-file SHA-256 and size.
pub(crate) fn verify_git_revision(
    root: &Path,
    file: &Path,
    revision: &str,
) -> Result<(String, String, u64), RpinError> {
    let blob = read_git_blob(root, file, revision)?;
    let (working_sha, working_size) =
        if crate::opener::is_text_or_code_path(&file.to_string_lossy())
            && blob.bytes.contains(&b'\n')
            && !blob.bytes.contains(&0)
        {
            verify_text_checkout(file, &blob)?
        } else {
            let sha = compute_bytes_sha256(&blob.bytes);
            verify_working_copy(file, &blob, &sha)?;
            (sha, blob.bytes.len() as u64)
        };
    Ok((blob.commit, working_sha, working_size))
}

pub(crate) fn resolve_git_file(
    root: &Path,
    file: &Path,
    revision: &str,
    fragment: Option<&Fragment>,
) -> Result<VerificationResolution, RpinError> {
    let blob = read_git_blob(root, file, revision)?;
    let sha = compute_bytes_sha256(&blob.bytes);
    let historical = crate::opener::is_text_or_code_path(&file.to_string_lossy());
    if historical {
        match fragment {
            Some(Fragment::Lines { start, end }) => {
                validate_line_reader(blob.bytes.as_slice(), *start, *end)?;
            }
            None => (),
            _ => {
                return Err(RpinError::unsupported(
                    "text/code handler only supports #L line fragments",
                ));
            }
        }
    } else {
        verify_working_copy(file, &blob, &sha)?;
        validate_file_fragment(file, fragment)?;
    }
    Ok(VerificationResolution {
        state: if historical {
            VerificationState::GitBlob
        } else {
            VerificationState::Verified
        },
        sha256: Some(sha),
        size_bytes: Some(blob.bytes.len() as u64),
        revision: Some(blob.commit),
        repository_path: historical.then_some(blob.repository),
    })
}
