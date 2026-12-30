use std::path::Path;
use super::git::{
    commit_all, fetch_remote, has_head_commit, has_staged_changes, inspect_repo,
    remote_branch_exists, run_git, run_git_maybe, stage_for_sync, upsert_managed_gitignore,
    RepoInspection,
};
use super::setup::{check_origin, remote_heads};
use super::types::{AttachmentStorageMode, GitSyncConfig, GitSyncContext, GitSyncPreview};

fn protected(path: &str) -> bool {
    path.split('/').any(|part| {
        let name = part.to_ascii_lowercase();
        matches!(name.as_str(), ".atlas" | ".glyph" | ".env" | ".ds_store" | "id_rsa" | "id_ed25519")
            || name.starts_with(".env.") || name.ends_with(".key") || name.ends_with(".pem")
    })
}

fn check_paths(paths: &str) -> Result<(), String> {
    if paths.split('\0').any(protected) {
        return Err("Protected files found. Review repository contents and history before syncing.".into());
    }
    Ok(())
}

pub fn check_tree(root: &Path, tip: &str) -> Result<(), String> {
    check_paths(&run_git(root, &["ls-tree", "-r", "--name-only", "-z", tip])?)?;
    let tree = run_git(root, &["ls-tree", "-r", "-z", tip])?;
    if tree.split('\0').any(|entry| entry.starts_with("120000 ") || entry.starts_with("160000 ")) {
        return Err("Review symbolic links and submodules before syncing.".into());
    }
    Ok(())
}

pub fn preflight(root: &Path) -> Result<(), String> {
    if has_staged_changes(root)? || !run_git(root, &["ls-files", "-u"])?.is_empty() {
        return Err("Commit or unstage existing changes and resolve conflicts before syncing.".into());
    }
    for state in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "sequencer"] {
        let path = run_git(root, &["rev-parse", "--git-path", state])?;
        if root.join(path).exists() {
            return Err("Finish your current Git operation before syncing.".into());
        }
    }
    check_paths(&run_git(root, &["ls-files", "-z"])?)?;
    run_git(root, &["var", "GIT_AUTHOR_IDENT"]).map_err(|_| "Set your Git author name and email first.")?;
    Ok(())
}

pub fn fetch(root: &Path, config: &GitSyncConfig, auto: bool) -> Result<bool, String> {
    preflight(root)?;
    check_origin(root, &config.remote_url)?;
    let branch = &config.branch;
    let heads = remote_heads(root, "origin")?;
    let published = heads.lines().any(|line| line.ends_with(&format!("\trefs/heads/{branch}")));
    if !published {
        if auto || !heads.is_empty() || config.last_success_at_ms.is_some() || remote_branch_exists(root, "origin", branch)? {
            return Err("Remote branch missing. Check origin before publishing manually.".into());
        }
    } else {
        if !has_head_commit(root)? {
            return Err("The remote has commits. Open a separate clone to avoid combining unrelated notes.".into());
        }
        fetch_remote(root, "origin", branch)?;
        let tip = format!("refs/remotes/origin/{branch}");
        check_tree(root, &tip)?;
        run_git(root, &["merge-base", "HEAD", &tip]).map_err(|_| "The local and remote histories are unrelated.")?;
    }
    if has_head_commit(root)? {
        let range = if published { format!("refs/remotes/origin/{branch}..HEAD") } else { "HEAD".into() };
        check_paths(&run_git(root, &["log", "--format=", "--no-renames", "--name-only", "-z", &range])?)?;
    }
    Ok(published)
}

pub(super) fn included(path: &str, config: &GitSyncConfig, context: &GitSyncContext) -> bool {
    if protected(path) {
        return false;
    }
    let options = &config.inclusions;
    let in_folder = |folder: &Option<String>| {
        folder.as_deref().filter(|value| !value.is_empty())
            .is_some_and(|value| Path::new(path).starts_with(value))
    };
    if matches!(context.attachment_storage_mode, Some(AttachmentStorageMode::SpecificFolder))
        && in_folder(&context.attachment_folder) {
        return options.include_attachments;
    }
    if in_folder(&context.templates_folder) {
        return options.include_templates;
    }
    path == ".gitignore" || path.ends_with(".md") || options.include_non_markdown_files
}

pub fn candidates(root: &Path, config: &GitSyncConfig, context: &GitSyncContext) -> Result<Vec<String>, String> {
    let changed = run_git(root, &["diff", "--no-renames", "--name-only", "-z"])?;
    let added = run_git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let mut files = std::collections::BTreeSet::new();
    for path in changed.split_terminator('\0').chain(added.split_terminator('\0')) {
        if !included(path, config, context) {
            continue;
        }
        let file = root.join(path);
        if file.is_symlink() || file.is_dir() || path.contains('�') {
            return Err("Review linked files, nested repositories and invalid filenames before syncing.".into());
        }
        files.insert(path.to_string());
    }
    Ok(files.into_iter().collect())
}

pub fn preview(root: &Path, config: &GitSyncConfig, context: &GitSyncContext) -> Result<GitSyncPreview, String> {
    if config.repo_mode == super::types::GitSyncRepoMode::ParentSpace {
        return super::scoped::preview(root, config, context);
    }
    if !matches!(inspect_repo(root)?, RepoInspection::AtRoot { .. }) {
        return Err("Open a dedicated notes repository.".into());
    }
    preflight(root)?;
    Ok(GitSyncPreview {
        files: candidates(root, config, context)?,
        head: run_git_maybe(root, &["rev-parse", "--verify", "HEAD"])?,
        remote: config.remote_url.clone(),
        branch: config.branch.clone(),
    })
}

pub fn snapshot(
    root: &Path,
    config: &GitSyncConfig,
    context: &GitSyncContext,
    message: &str,
    approval: Option<&GitSyncPreview>,
) -> Result<(), String> {
    preflight(root)?;
    upsert_managed_gitignore(root, &config.inclusions, context)?;
    if !run_git(root, &["ls-files", "-ci", "--exclude-standard", "-z"])?.is_empty() {
        return Err("Tracked files match ignore rules. Review exclusions before syncing.".into());
    }
    let paths = candidates(root, config, context)?;
    if let Some(review) = approval {
        if paths.iter().any(|path| path != ".gitignore" && review.files.binary_search(path).is_err()) {
            return Err("The file list changed. Review the first sync again.".into());
        }
    }
    stage_for_sync(root, &paths)?;
    if has_staged_changes(root)? {
        let staged = run_git(root, &["diff", "--cached", "--no-renames", "--name-only", "-z"])?;
        if staged.split_terminator('\0').any(|path| paths.binary_search_by(|item| item.as_str().cmp(path)).is_err()) {
            return Err("Unexpected staged changes. Review the index before syncing.".into());
        }
        commit_all(root, message)?;
    }
    Ok(())
}
