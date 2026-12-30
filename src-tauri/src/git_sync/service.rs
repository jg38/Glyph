use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::space::state::{is_no_space_session_error, SpaceState};

use super::git::{
    ahead_behind_counts, git_is_installed, has_head_commit,
    inspect_repo, merge_remote, overlapping_change_risk, push_remote,
    working_tree_change_count, RepoInspection,
};
use super::store::{load_store, save_store};
use super::types::{
    GitSyncConfig, GitSyncConfigPatch, GitSyncPhase, GitSyncRepoMode, GitSyncRunMode,
    GitSyncRunRequest, GitSyncStatus,
};

#[derive(Debug, Clone)]
struct RuntimeStatus {
    phase: GitSyncPhase,
    is_syncing: bool,
    message: Option<String>,
}

impl Default for RuntimeStatus {
    fn default() -> Self {
        Self {
            phase: GitSyncPhase::Idle,
            is_syncing: false,
            message: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct GitSyncState {
    active: Arc<Mutex<std::collections::HashSet<PathBuf>>>,
    runtime: Arc<Mutex<HashMap<String, RuntimeStatus>>>,
}

struct SyncResetGuard {
    state: GitSyncState,
    root: PathBuf,
}

impl GitSyncState {
    fn reserve(&self, root: &Path) -> Result<SyncResetGuard, String> {
        let root = root.canonicalize().map_err(|error| error.to_string())?;
        if !self.active.lock().map_err(|_| "Git state unavailable")?.insert(root.clone()) {
            return Err("A Git operation is already running for this space.".into());
        }
        Ok(SyncResetGuard { state: self.clone(), root })
    }
}

impl Drop for SyncResetGuard {
    fn drop(&mut self) {
        if let Ok(mut runtimes) = self.state.runtime.lock() {
            if let Some(runtime) = runtimes.get_mut(&runtime_key(&self.root)) {
                if runtime.is_syncing {
                    *runtime = RuntimeStatus::default();
                }
            }
        }
        if let Ok(mut active) = self.state.active.lock() {
            active.remove(&self.root);
        }
    }
}

pub fn setup(
    app: &AppHandle,
    state: &GitSyncState,
    root: &Path,
    label: &str,
    remote: &str,
    name: &str,
    email: &str,
) -> Result<(), String> {
    let _guard = state.reserve(root)?;
    super::setup::configure(root, remote.trim(), name.trim(), email.trim())?;
    let status = read_status_for_root(state, Some(root))?;
    emit_status(app, root, label, &status);
    Ok(())
}

fn runtime_key(space_root: &Path) -> String {
    space_root.canonicalize().unwrap_or_else(|_| space_root.to_path_buf()).to_string_lossy().to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn emit_status(app: &AppHandle, space_root: &Path, window_label: &str, status: &GitSyncStatus) {
    // A sync can outlive the window's space; drop statuses for a space it no longer shows.
    // Hold the sessions lock through the emit so a space switch can't land in between.
    let Some(space_state) = app.try_state::<SpaceState>() else {
        return;
    };
    let Ok(sessions) = space_state.sessions.lock() else {
        return;
    };
    if sessions
        .get(window_label)
        .is_some_and(|session| session.root == space_root)
    {
        let _ = app.emit_to(window_label, "git_sync:status", status.clone());
    }
}

fn set_runtime(
    app: &AppHandle,
    git_state: &GitSyncState,
    space_root: &Path,
    window_label: &str,
    phase: GitSyncPhase,
    is_syncing: bool,
    message: Option<String>,
) -> Result<(), String> {
    {
        let key = runtime_key(space_root);
        let mut runtimes = git_state
            .runtime
            .lock()
            .map_err(|_| "git sync state poisoned".to_string())?;
        let runtime = runtimes.entry(key).or_default();
        runtime.phase = phase;
        runtime.is_syncing = is_syncing;
        runtime.message = message;
    }
    let status = read_status_for_root(git_state, Some(space_root))?;
    emit_status(app, space_root, window_label, &status);
    Ok(())
}

fn normalize_interval(interval: u32) -> u32 {
    interval.clamp(1, 24 * 60)
}

#[derive(Debug, Clone, Default)]
struct RepoHealth {
    local_change_count: u32,
    ahead_count: u32,
    behind_count: u32,
    preflight_issue: Option<String>,
    conflict_risk: Option<String>,
}

fn inspect_repo_health(
    space_root: &Path,
    inspection: &RepoInspection,
    config: Option<&GitSyncConfig>,
) -> Result<RepoHealth, String> {
    let mut health = RepoHealth::default();

    if let Some(cfg) = config.filter(|c| c.repo_mode == GitSyncRepoMode::ParentSpace) {
        if let Err(issue) = super::scoped::history(space_root, cfg) {
            health.preflight_issue = Some(issue);
        }
        return Ok(health);
    }
    let RepoInspection::AtRoot {
        branch,
        primary_remote,
    } = inspection
    else {
        return Ok(health);
    };

    health.local_change_count = working_tree_change_count(space_root)?;

    let Some(config) = config else {
        return Ok(health);
    };
    if primary_remote.as_ref() != Some(&config.remote_url) {
        health.preflight_issue = Some("Check the configured origin for this space.".into());
        return Ok(health);
    }

    match branch.as_deref() {
        None => {
            health.preflight_issue = Some(
                "Git is in a detached HEAD state. Switch back to a branch before syncing."
                    .to_string(),
            );
            return Ok(health);
        }
        Some(current) if current != config.branch => {
            health.preflight_issue = Some(format!(
                "Atlas expects branch {}, but the repo is currently on {}.",
                config.branch, current
            ));
            return Ok(health);
        }
        _ => {}
    }

    if !has_head_commit(space_root)? {
        return Ok(health);
    }

    let (ahead, behind) = ahead_behind_counts(space_root, "origin", &config.branch)?;
    health.ahead_count = ahead;
    health.behind_count = behind;
    health.conflict_risk = overlapping_change_risk(space_root, "origin", &config.branch)?;

    Ok(health)
}

fn config_to_status(
    config: Option<GitSyncConfig>,
    inspection: RepoInspection,
    git_installed: bool,
    runtime: RuntimeStatus,
    health: RepoHealth,
) -> GitSyncStatus {
    let mut status = GitSyncStatus {
        git_installed,
        phase: runtime.phase,
        is_syncing: runtime.is_syncing,
        message: runtime.message,
        ..GitSyncStatus::default()
    };

    match inspection {
        RepoInspection::None => {
            status.repo_detected = false;
        }
        RepoInspection::AtRoot {
            branch,
            primary_remote,
        } => {
            status.repo_detected = true;
            status.repo_root_matches_space = true;
            status.detected_branch = branch;
            status.detected_remote_url = primary_remote;
        }
        RepoInspection::Nested { prefix, branch, primary_remote, .. } => {
            status.repo_detected = true;
            status.space_prefix = Some(prefix);
            status.detected_branch = branch;
            status.detected_remote_url = primary_remote;
            status.unsupported_parent_repo = config.as_ref().is_some_and(|cfg| cfg.repo_mode != GitSyncRepoMode::ParentSpace);
        }
    }

    if let Some(config) = config {
        status.configured = true;
        status.repo_mode = Some(config.repo_mode);
        status.remote_url = Some(config.remote_url);
        status.branch = Some(config.branch);
        status.enabled = config.enabled;
        status.paused = config.paused;
        status.auto_sync_prompted = config.auto_sync_prompted;
        status.prompt_for_commit_message = config.prompt_for_commit_message;
        status.interval_minutes = config.interval_minutes;
        status.conflict_policy = config.conflict_policy;
        status.inclusions = config.inclusions;
        status.last_success_at_ms = config.last_success_at_ms;
        status.last_attempted_at_ms = config.last_attempted_at_ms;
        status.last_error = config.last_error;
        status.consecutive_auto_sync_failures = config.consecutive_auto_sync_failures;
    }

    status.local_change_count = health.local_change_count;
    status.ahead_count = health.ahead_count;
    status.behind_count = health.behind_count;
    status.preflight_issue = health.preflight_issue;
    status.conflict_risk = health.conflict_risk;

    status
}

fn read_status_for_root(
    git_state: &GitSyncState,
    space_root: Option<&Path>,
) -> Result<GitSyncStatus, String> {
    let Some(space_root) = space_root else {
        return Ok(GitSyncStatus::default());
    };
    let git_installed = git_is_installed();
    let inspection = if git_installed {
        inspect_repo(space_root)?
    } else {
        RepoInspection::None
    };
    let mut status_load_error = None;
    let config = if git_installed {
        match load_store(space_root) {
            Ok(config) => config,
            Err(error) => {
                status_load_error = Some(error);
                None
            }
        }
    } else {
        None
    };
    let runtime = git_state
        .runtime
        .lock()
        .map_err(|_| "git sync state poisoned".to_string())?
        .get(&runtime_key(space_root))
        .cloned()
        .unwrap_or_default();
    let health = if git_installed {
        inspect_repo_health(space_root, &inspection, config.as_ref())?
    } else {
        RepoHealth::default()
    };
    let mut status = config_to_status(config, inspection, git_installed, runtime, health);
    if status.last_error.is_none() {
        status.last_error = status_load_error;
    }
    Ok(status)
}

pub fn read_status_internal(
    git_state: &GitSyncState,
    space_state: &SpaceState,
    window_label: &str,
) -> Result<GitSyncStatus, String> {
    let space_root = match space_state.root_for_window_label(window_label) {
        Ok(root) => root,
        Err(error) if is_no_space_session_error(&error) => return Ok(GitSyncStatus::default()),
        Err(error) => return Err(error),
    };
    read_status_for_root(git_state, Some(&space_root))
}

fn load_config(space_root: &Path) -> Result<GitSyncConfig, String> {
    load_store(space_root)?.ok_or_else(|| "Git Sync is not configured for this space.".to_string())
}

pub fn update_git_sync_config(
    app: AppHandle,
    git_state: &GitSyncState,
    space_root: PathBuf,
    window_label: &str,
    patch: GitSyncConfigPatch,
) -> Result<GitSyncConfig, String> {
    let _guard = git_state.reserve(&space_root)?;
    let mut config = load_config(&space_root)?;
    if let Some(enabled) = patch.enabled {
        if enabled && config.last_success_at_ms.is_none() {
            return Err("Run a manual sync before enabling automatic sync.".into());
        }
        config.enabled = enabled;
    }
    if let Some(policy) = patch.conflict_policy {
        config.conflict_policy = policy;
    }
    if let Some(interval) = patch.interval_minutes {
        config.interval_minutes = normalize_interval(interval);
    }
    if let Some(inclusions) = patch.inclusions {
        config.inclusions = inclusions;
    }
    if let Some(paused) = patch.paused {
        config.paused = paused;
    }
    if let Some(auto_sync_prompted) = patch.auto_sync_prompted {
        config.auto_sync_prompted = auto_sync_prompted;
    }
    if let Some(prompt_for_commit_message) = patch.prompt_for_commit_message {
        config.prompt_for_commit_message = prompt_for_commit_message;
    }
    if patch.enabled.is_some() || patch.paused.is_some() {
        config.auto_sync_prompted = true;
    }
    save_store(&space_root, &config)?;
    let status = read_status_for_root(git_state, Some(&space_root))?;
    emit_status(&app, &space_root, window_label, &status);
    Ok(config)
}

pub fn run_git_sync(
    app: AppHandle,
    git_state: &GitSyncState,
    space_root: PathBuf,
    window_label: &str,
    request: GitSyncRunRequest,
) -> Result<GitSyncStatus, String> {
    if !git_is_installed() {
        return Err("Git is not installed on this system.".to_string());
    }
    let guard = git_state.reserve(&space_root)?;
    let config = load_config(&space_root)?;
    if request.mode == GitSyncRunMode::Auto && (!config.enabled || config.paused || config.last_success_at_ms.is_none()) {
        return read_status_for_root(git_state, Some(&space_root));
    }

    {
        let mut runtimes = git_state
            .runtime
            .lock()
            .map_err(|_| "git sync state poisoned".to_string())?;
        let runtime = runtimes.entry(runtime_key(&space_root)).or_default();
        runtime.is_syncing = true;
        runtime.phase = GitSyncPhase::Fetching;
        runtime.message = Some("Fetching remote changes".to_string());
    }
    let initial = read_status_for_root(git_state, Some(&space_root))?;
    emit_status(&app, &space_root, window_label, &initial);

    let git_state = git_state.clone();
    let window_label = window_label.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        if let Err(error) =
            run_git_sync_background(app, git_state, space_root, window_label, request)
        {
            tracing::error!("git sync background task failed: {error}");
        }
    });

    Ok(initial)
}

fn run_git_sync_background(
    app: AppHandle,
    git_state: GitSyncState,
    space_root: PathBuf,
    window_label: String,
    request: GitSyncRunRequest,
) -> Result<(), String> {
    let mut config = load_config(&space_root)?;
    let is_auto = request.mode == GitSyncRunMode::Auto;
    let commit_message = if !is_auto && config.prompt_for_commit_message {
        request
            .commit_message
            .as_deref()
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .unwrap_or("Atlas sync")
    } else {
        "Atlas sync"
    };

    let run_result = (|| -> Result<(), String> {
        if config.repo_mode == GitSyncRepoMode::ParentSpace {
            config.last_attempted_at_ms = Some(now_ms());
            return super::scoped::synchronize(&space_root, &config, &request, commit_message, |change| {
                crate::note_mutation::emit_changed(&app, &window_label, &change);
            });
        }
        let inspection = inspect_repo(&space_root)?;
        match &inspection {
            RepoInspection::Nested { .. } => {
                return Err("The active space is inside a larger Git repository. Atlas only supports repos rooted at the space path.".to_string());
            }
            RepoInspection::AtRoot { .. } => {}
            RepoInspection::None => {
                return Err("No Git repository exists at the active space root.".to_string());
            }
        }

        let health = inspect_repo_health(&space_root, &inspection, Some(&config))?;
        if let Some(issue) = health.preflight_issue {
            return Err(issue);
        }
        config.last_attempted_at_ms = Some(now_ms());
        config.last_error = None;
        save_store(&space_root, &config)?;


        let remote_name = "origin";
        let branch = config.branch.clone();

        set_runtime(
            &app,
            &git_state,
            &space_root,
            &window_label,
            GitSyncPhase::Fetching,
            true,
            Some("Fetching remote changes".to_string()),
        )?;
        let published = super::safety::fetch(&space_root, &config, is_auto)?;

        set_runtime(
            &app,
            &git_state,
            &space_root,
            &window_label,
            GitSyncPhase::Committing,
            true,
            Some("Preparing local snapshot".to_string()),
        )?;
        let approval = request.approval.as_ref();
        if config.last_success_at_ms.is_none()
            && (is_auto || approval != Some(&super::safety::preview(&space_root, &config, &request.context)?)) {
            return Err("Review the first manual sync before publishing.".into());
        }
        super::safety::snapshot(&space_root, &config, &request.context, commit_message, approval)?;

        if published {
            set_runtime(
                &app,
                &git_state,
                &space_root,
                &window_label,
                GitSyncPhase::Pulling,
                true,
                Some("Merging remote changes".to_string()),
            )?;
            merge_remote(&space_root, remote_name, &branch)?;
        }

        set_runtime(
            &app,
            &git_state,
            &space_root,
            &window_label,
            GitSyncPhase::Pushing,
            true,
            Some("Pushing to remote".to_string()),
        )?;
        super::setup::check_origin(&space_root, &config.remote_url)?;
        let set_upstream = !published;
        push_remote(&space_root, remote_name, &branch, set_upstream)?;
        Ok(())
    })();

    match run_result {
        Ok(()) => {
            config.last_success_at_ms = Some(now_ms());
            config.last_error = None;
            config.consecutive_auto_sync_failures = 0;
            config.paused = false;
            save_store(&space_root, &config)?;
            let _ = set_runtime(
                &app,
                &git_state,
                &space_root,
                &window_label,
                GitSyncPhase::Success,
                false,
                Some("Sync complete".to_string()),
            );
            let status = read_status_for_root(&git_state, Some(&space_root))?;
            emit_status(&app, &space_root, &window_label, &status);
            Ok(())
        }
        Err(error) => {
            config.last_error = Some(error.clone());
            if is_auto {
                config.consecutive_auto_sync_failures =
                    config.consecutive_auto_sync_failures.saturating_add(1);
                if config.consecutive_auto_sync_failures >= 3 {
                    config.paused = true;
                }
            }
            save_store(&space_root, &config)?;
            let _ = set_runtime(
                &app,
                &git_state,
                &space_root,
                &window_label,
                GitSyncPhase::Error,
                false,
                Some(error.clone()),
            );
            Err(error)
        }
    }
}

pub fn read_config(
    space_state: &SpaceState,
    window_label: &str,
) -> Result<Option<GitSyncConfig>, String> {
    let space_root = match space_state.root_for_window_label(window_label) {
        Ok(root) => root,
        Err(error) if is_no_space_session_error(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    load_store(&space_root)
}

pub fn read_status(
    git_state: State<'_, GitSyncState>,
    space_state: State<'_, SpaceState>,
    window_label: &str,
) -> Result<GitSyncStatus, String> {
    read_status_internal(&git_state, &space_state, window_label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_sync::{git::run_git, safety, setup, types::GitSyncContext};
    use std::fs;

    fn directory() -> PathBuf {
        let root = std::env::temp_dir().join(format!("atlas-sync-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn independent_repository_and_exclusive_operations() {
        let parent = directory();
        run_git(&parent, &["init"]).unwrap();
        let child = parent.join("space");
        fs::create_dir(&child).unwrap();
        assert!(setup::configure(&child, "", "", "").is_err());
        fs::write(parent.join(".gitignore"), "/space/\n").unwrap();
        setup::configure(&child, "", "", "").unwrap();
        assert!(matches!(inspect_repo(&child).unwrap(), RepoInspection::AtRoot { .. }));
        let state = GitSyncState::default();
        let guard = state.reserve(&child).unwrap();
        assert!(state.reserve(&child.join(".")).is_err());
        drop(guard);
        assert!(state.reserve(&child).is_ok());
        assert!(run_git(&parent, &["ls-files"]).unwrap().is_empty());
    }

    #[test]
    fn publication_and_two_device_conflict() {
        let bare = directory();
        run_git(&bare, &["init", "--bare", "-b", "main"]).unwrap();
        let url = bare.to_str().unwrap();
        let a = directory();
        let b = directory();
        let context = GitSyncContext::default();
        let configure = |root: &Path| {
            setup::configure(root, url, "Atlas Test", "test@example.invalid").unwrap();
            let config = load_config(root).unwrap();
            assert!(!config.enabled);
            config
        };
        let first = configure(&a);
        fs::write(a.join("note.md"), "first").unwrap();
        fs::write(a.join("exclude.txt"), "private").unwrap();
        fs::write(a.join("private.key"), "private").unwrap();
        fs::write(a.join(".env"), "private").unwrap();
        fs::write(a.join(".atlas/private.md"), "private").unwrap();
        let approval = safety::preview(&a, &first, &context).unwrap();
        assert_eq!(approval.files, ["note.md"]);
        assert!(safety::fetch(&a, &first, true).is_err());
        assert!(!safety::fetch(&a, &first, false).unwrap());
        safety::snapshot(&a, &first, &context, "first", Some(&approval)).unwrap();
        assert_eq!(run_git(&a, &["ls-files"]).unwrap(), ".gitignore\nnote.md");
        push_remote(&a, "origin", "main", true).unwrap();
        setup::clone_into(&b, url).unwrap();
        assert_eq!(fs::read_to_string(b.join("note.md")).unwrap(), "first");
        assert!(setup::clone_into(&b, url).is_err());
        let second = configure(&b);
        fs::write(a.join("incoming.md"), "incoming").unwrap();
        safety::snapshot(&a, &first, &context, "new note", None).unwrap();
        push_remote(&a, "origin", "main", false).unwrap();
        assert!(safety::fetch(&b, &second, false).unwrap());
        safety::snapshot(&b, &second, &context, "no changes", None).unwrap();
        merge_remote(&b, "origin", "main").unwrap();
        assert_eq!(fs::read_to_string(b.join("incoming.md")).unwrap(), "incoming");
        fs::write(a.join("note.md"), "remote").unwrap();
        safety::snapshot(&a, &first, &context, "remote", None).unwrap();
        push_remote(&a, "origin", "main", false).unwrap();
        fs::write(b.join("note.md"), "local").unwrap();
        assert!(safety::fetch(&b, &second, false).unwrap());
        safety::snapshot(&b, &second, &context, "local", None).unwrap();
        assert!(merge_remote(&b, "origin", "main").unwrap_err().contains("note.md"));
        assert_eq!(fs::read_to_string(b.join("note.md")).unwrap(), "local");
        assert_eq!(run_git(&bare, &["show", "main:note.md"]).unwrap(), "remote");
        fs::write(a.join("other.md"), "staged").unwrap();
        run_git(&a, &["add", "other.md"]).unwrap();
        assert!(safety::snapshot(&a, &first, &context, "skip", None).is_err());
        assert_eq!(run_git(&a, &["diff", "--cached", "--name-only"]).unwrap(), "other.md");
    }

    #[test]
    fn review_rejects_new_files_and_protected_history() {
        let bare = directory();
        run_git(&bare, &["init", "--bare", "-b", "main"]).unwrap();
        let root = directory();
        setup::configure(&root, bare.to_str().unwrap(), "Atlas Test", "test@example.invalid").unwrap();
        let config = load_config(&root).unwrap();
        let context = GitSyncContext::default();
        let approval = safety::preview(&root, &config, &context).unwrap();
        fs::write(root.join("late.md"), "added after review").unwrap();
        assert!(safety::snapshot(&root, &config, &context, "skip", Some(&approval)).is_err());
        assert!(!has_head_commit(&root).unwrap());
        assert!(!super::super::git::has_staged_changes(&root).unwrap());
        fs::write(root.join(".env"), "dummy").unwrap();
        run_git(&root, &["add", "-f", ".env"]).unwrap();
        run_git(&root, &["commit", "-m", "protected"]).unwrap();
        assert!(safety::preflight(&root).is_err());
        run_git(&root, &["rm", "--cached", ".env"]).unwrap();
        run_git(&root, &["commit", "-m", "untrack"]).unwrap();
        assert!(safety::fetch(&root, &config, false).unwrap_err().contains("Protected"));
        assert!(!has_head_commit(&bare).unwrap());
    }

    #[test]
    fn rejects_credentials_and_unsafe_transports() {
        for url in ["https://key@example.org/notes", "https://example.org/notes?token=x", "ext::command", "file:///notes", "-oProxyCommand=x"] {
            assert!(setup::parse_remote(url).is_err());
        }
        assert!(setup::parse_remote("git@example.org:team/notes.git").is_ok());
        assert!(setup::validate_remote("https://127.0.0.1/notes").is_err());
    }
}
