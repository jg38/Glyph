use std::path::Path;
use url::Url;

use super::git::{has_head_commit, inspect_repo, run_git, run_git_maybe, RepoInspection};
use super::store::{load_store, save_store};
use super::types::{GitSyncConfig, GitSyncRepoMode};

pub fn parse_remote(raw: &str) -> Result<Url, String> {
    let invalid = "Use an HTTPS or SSH repository URL without passwords, tokens or query parameters.";
    if !["https://", "ssh://git@", "git@"].iter().any(|prefix| raw.starts_with(prefix)) {
        return Err(invalid.into());
    }
    if raw.contains(['\\', '?', '#']) || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid.into());
    }
    let url = if let Some((host, path)) = raw.strip_prefix("git@").and_then(|s| s.split_once(':')) {
        Url::parse(&format!("ssh://git@{host}/{path}"))
    } else {
        Url::parse(raw)
    }.map_err(|_| invalid)?;
    if url.host_str().is_none() || url.password().is_some() || url.path().len() < 2
        || !matches!((url.scheme(), url.username()), ("https", "") | ("ssh", "git")) {
        return Err(invalid.into());
    }
    Ok(url)
}

pub fn check_remote_format(raw: &str) -> Result<(), String> {
    #[cfg(test)]
    if Path::new(raw).starts_with(std::env::temp_dir()) && Path::new(raw).is_absolute() {
        return Ok(());
    }
    parse_remote(raw).map(|_| ())
}

pub fn validate_remote(raw: &str) -> Result<(), String> {
    #[cfg(test)]
    if Path::new(raw).is_absolute() {
        return check_remote_format(raw);
    }
    let url = parse_remote(raw)?;
    let host = url.host_str().ok_or("Missing host")?;
    let probe = Url::parse(&format!("https://{host}/")).map_err(|_| "Invalid host")?;
    crate::net::validate_url_host(&probe, false)
}

pub fn check_origin(root: &Path, expected: &str) -> Result<(), String> {
    for args in [vec!["remote", "get-url", "--all", "origin"],
                 vec!["remote", "get-url", "--push", "--all", "origin"]] {
        if run_git(root, &args)? != expected {
            return Err("Fetch and push must use the same configured origin.".into());
        }
    }
    validate_remote(expected)
}

pub fn remote_heads(root: &Path, remote: &str) -> Result<String, String> {
    run_git(root, &["ls-remote", "--heads", "--", remote])
        .map_err(|_| "Cannot read remote branches. Check the URL, network and Git credentials.".into())
}

fn initialize(root: &Path) -> Result<(), String> {
    if root.join(".git").symlink_metadata().is_ok() {
        return Err("A Git directory already exists. Check the repository before continuing.".into());
    }
    if let RepoInspection::Nested { repo_root, .. } = inspect_repo(root)? {
        let parent = Path::new(&repo_root);
        let canonical = root.canonicalize().map_err(|e| e.to_string())?;
        let relative = canonical.strip_prefix(parent).map_err(|_| "Invalid parent")?
            .to_str().ok_or("Invalid folder name")?;
        if run_git_maybe(parent, &["check-ignore", "--", relative])?.is_none()
            || !run_git(parent, &["--literal-pathspecs", "ls-files", "-z", "--", relative])?.is_empty() {
            return Err("Choose a separate space. The parent repository must ignore this entire folder and track none of its files.".into());
        }
    }
    run_git(root, &["init", "-b", super::types::DEFAULT_GIT_SYNC_BRANCH, "."])?;
    Ok(())
}

pub fn configure(root: &Path, remote: &str, name: &str, email: &str) -> Result<(), String> {
    if load_store(root)?.is_some() {
        return Err("Git Sync is already configured.".into());
    }
    if name.is_empty() != email.is_empty() || name.contains(['<', '>', '\n', '\r'])
        || (!email.is_empty() && (!email.contains('@') || email.contains(['<', '>', ' ', '\n', '\r']))) {
        return Err("Enter both a Git author name and email, or leave both blank.".into());
    }
    let inspection = inspect_repo(root)?;
    if !remote.is_empty() && matches!(inspection, RepoInspection::Nested { .. }) {
        return super::scoped::connect(root, remote, name, email);
    }
    let existing = matches!(inspection, RepoInspection::AtRoot { .. });
    if !remote.is_empty() {
        validate_remote(remote)?;
    }
    if !existing {
        initialize(root)?;
    }
    let RepoInspection::AtRoot { branch: Some(branch), primary_remote } = inspect_repo(root)? else {
        return Err("Switch to a local branch first.".into());
    };
    run_git(root, &["check-ref-format", "--branch", &branch])?;
    if !remote.is_empty() {
        if primary_remote.is_some() {
            check_origin(root, remote)?;
        } else if run_git(root, &["ls-remote", "--get-url", "--", remote])? != remote {
            return Err("Git URL rewriting is unsupported.".into());
        }
        let heads = remote_heads(root, remote)?;
        if !heads.is_empty() && (!has_head_commit(root)? || !heads.lines().any(|line| line.ends_with(&format!("\trefs/heads/{branch}")))) {
            return Err("Open a clone of this repository in a separate folder. No notes were merged.".into());
        }
        if primary_remote.is_none() {
            run_git(root, &["remote", "add", "origin", remote])?;
        }
    }
    if name.is_empty() && !remote.is_empty() {
        run_git(root, &["var", "GIT_AUTHOR_IDENT"]).map_err(|_| "Enter your name and email to configure this repository.")?;
    }
    if !name.is_empty() {
        run_git(root, &["config", "--local", "user.name", name])?;
        run_git(root, &["config", "--local", "user.email", email])?;
    }
    if remote.is_empty() {
        return Ok(());
    }
    let mode = if existing { GitSyncRepoMode::AdoptedExistingRepo } else { GitSyncRepoMode::ManagedNewRepo };
    let mut config = GitSyncConfig::with_remote(remote.into(), branch, mode);
    config.enabled = false;
    config.auto_sync_prompted = true;
    save_store(root, &config)
}

pub fn clone_into(root: &Path, remote: &str) -> Result<(), String> {
    validate_remote(remote)?;
    if root.read_dir().map_err(|e| e.to_string())?.next().is_some() {
        return Err("Choose an empty folder for the new space.".into());
    }
    if !matches!(inspect_repo(root)?, RepoInspection::None) {
        return Err("Choose a folder outside other Git repositories.".into());
    }
    if run_git(root, &["ls-remote", "--get-url", "--", remote])? != remote {
        return Err("Git URL rewriting is unsupported.".into());
    }
    run_git(root, &["clone", "--no-checkout", "--single-branch", "--no-tags", "--", remote, "."])
        .map_err(|_| "Clone failed. Check the URL and access to the repository.")?;
    if has_head_commit(root)? {
        super::safety::check_tree(root, "HEAD")?;
        run_git(root, &["read-tree", "-m", "-u", "HEAD"])?;
    }
    Ok(())
}
