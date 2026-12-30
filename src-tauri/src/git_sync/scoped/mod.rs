mod files;
mod sync;

use std::path::{Path, PathBuf};
use std::fs;
use crate::utils::sha256_hex;

use super::git::{inspect_repo, run_git, run_git_maybe, RepoInspection};
use super::setup::check_origin;
use super::types::{GitSyncConfig, GitSyncContext, GitSyncPreview, GitSyncRepoMode};
pub(super) use sync::synchronize;

struct Space<'a> {
    root: &'a Path,
    parent: String,
    private: PathBuf,
    prefix: String,
    branch: String,
    remote: String,
}

impl<'a> Space<'a> {
    fn detect(root: &'a Path) -> Result<Self, String> {
        let RepoInspection::Nested {
            repo_root, prefix, branch: Some(branch), primary_remote: Some(remote),
        } = inspect_repo(root)? else {
            return Err("A parent repository with an active branch and origin is required.".into());
        };
        if prefix.is_empty() || !prefix.ends_with('/') || prefix.contains(['\\', '�']) {
            return Err("Invalid space folder.".into());
        }
        let canonical = root.canonicalize().map_err(|e| e.to_string())?;
        let index = crate::index::paths::index_root_path()?;
        let id = sha256_hex(canonical.as_os_str().as_encoded_bytes());
        let private = index.parent().ok_or("Missing application directory")?
            .join("SpaceGit")
            .join(id);
        Ok(Self { root, parent: repo_root, private, prefix, branch, remote })
    }

    fn checked(root: &'a Path, config: &GitSyncConfig) -> Result<Self, String> {
        let space = Self::detect(root)?;
        if config.repo_mode != GitSyncRepoMode::ParentSpace
            || space.remote != config.remote_url || space.branch != config.branch
            || space.private.is_symlink() || space.private.join(".git").is_symlink()
            || !space.private.join(".git").is_dir()
            || run_git(&space.private, &["config", "--local", "atlas.prefix"])? != space.prefix
            || run_git(&space.private, &["remote", "get-url", "origin"])? != space.remote {
            return Err("Space path, Git branch or origin changed. Check the original checkout.".into());
        }
        Ok(space)
    }

    fn fetch(&self) -> Result<String, String> {
        check_origin(self.root, &self.remote)?;
        check_origin(&self.private, &self.remote)?;
        let branch = format!("refs/heads/{}", self.branch);
        run_git(&self.private, &["fetch", "--no-tags", "--no-recurse-submodules", "origin", &branch])
            .map_err(|_| "Could not fetch the space branch. Check access and connectivity.")?;
        run_git(&self.private, &["rev-parse", "--verify", "FETCH_HEAD"])
    }

    fn lock(&self) -> Result<fs::File, String> {
        let lock = fs::File::options().create(true).write(true).truncate(false)
            .open(self.private.join(".git/atlas.lock")).map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|_| "Another window is syncing this space.")?;
        Ok(lock)
    }
}

pub(super) fn connect(root: &Path, remote: &str, name: &str, email: &str) -> Result<(), String> {
    let space = Space::detect(root)?;
    if remote != space.remote {
        return Err("Use the parent repository's origin for this space.".into());
    }
    check_origin(root, remote)?;
    if run_git_maybe(root, &["check-ignore", "--", "."])?.is_some() {
        return Err("The parent repository ignores this folder. Choose a tracked space.".into());
    }
    let db = &space.private;
    if db.starts_with(&space.parent) {
        return Err("Choose a repository outside the Atlas application data directory.".into());
    }
    if db.is_symlink() || db.join(".git").is_symlink() {
        return Err("Git Sync requires a private repository directory.".into());
    }
    fs::create_dir_all(db).map_err(|e| e.to_string())?;
    if !db.join(".git").exists() {
        run_git(db, &["init", "-b", "atlas-base", "."])?;
    }
    let _lock = space.lock()?;
    if run_git_maybe(db, &["remote", "get-url", "origin"])?.is_some() {
        run_git(db, &["remote", "set-url", "origin", remote])?;
    } else {
        run_git(db, &["remote", "add", "origin", remote])?;
    }
    for (key, value) in [("user.name", name), ("user.email", email)] {
        let author = if value.is_empty() {
            run_git(root, &["config", "--get", key]).map_err(|_| "Enter a Git author name and email.")?
        } else {
            value.to_string()
        };
        run_git(db, &["config", "--local", key, &author])?;
    }
    let tip = space.fetch()?;
    run_git(db, &["fetch", "--no-tags", "--no-recurse-submodules", &space.parent, "HEAD"])?;
    let base = run_git(db, &["merge-base", "FETCH_HEAD", &tip])
        .map_err(|_| "The local and remote branches have no shared history.")?;
    run_git(db, &["config", "--local", "atlas.prefix", &space.prefix])?;
    run_git(db, &["update-ref", "HEAD", &base])?;
    let previous = db.join(".git/atlas-files.json");
    if previous.exists() {
        fs::remove_file(previous).map_err(|e| e.to_string())?;
    }
    let mut config = GitSyncConfig::with_remote(remote.into(), space.branch, GitSyncRepoMode::ParentSpace);
    config.auto_sync_prompted = true;
    super::store::save_store(root, &config)
}

pub(super) fn history(root: &Path, config: &GitSyncConfig) -> Result<(PathBuf, String), String> {
    let space = Space::checked(root, config)?;
    Ok((space.private, space.prefix))
}

pub(super) fn preview(root: &Path, config: &GitSyncConfig, context: &GitSyncContext) -> Result<GitSyncPreview, String> {
    let space = Space::checked(root, config)?;
    let base = space.baseline(config, context)?;
    let local = space.local(&base, config, context)?;
    Ok(GitSyncPreview {
        files: files::changes(&base, &local).into_iter().collect(),
        head: Some(run_git(&space.private, &["rev-parse", "HEAD"])?),
        remote: space.remote,
        branch: space.branch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_sync::{setup, store::load_store, types::{GitSyncRunMode, GitSyncRunRequest}};

    #[test]
    fn unresolved_sibling_conflict_is_preserved() {
        let _guard = crate::index::paths::test_index_root_lock();
        let lab = std::env::temp_dir().join(format!("atlas-conflict-{}", uuid::Uuid::new_v4()));
        crate::index::paths::init_test_index_root(lab.join("index"));
        let bare = lab.join("remote.git");
        let repo = lab.join("vault");
        let space = repo.join("notes");
        fs::create_dir_all(&space).unwrap();
        fs::create_dir(&bare).unwrap();
        let git = |args: &[&str]| run_git(&repo, args).unwrap();
        let url = bare.to_str().unwrap();
        run_git(&bare, &["init", "--bare", "-b", "main"]).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "--local", "user.name", "Fixture"]);
        git(&["config", "--local", "user.email", "fixture@example.invalid"]);
        git(&["remote", "add", "origin", url]);
        let other = repo.join("sibling.md");
        fs::write(&other, "base").unwrap();
        git(&["add", "sibling.md"]);
        git(&["commit", "-m", "base"]);
        git(&["push", "origin", "main"]);
        git(&["switch", "-c", "side"]);
        fs::write(&other, "side").unwrap();
        git(&["commit", "-am", "side"]);
        git(&["switch", "main"]);
        fs::write(&other, "main").unwrap();
        git(&["commit", "-am", "main"]);
        assert!(run_git(&repo, &["merge", "side"]).is_err());
        let unmerged = git(&["ls-files", "-u"]);
        assert!(!unmerged.is_empty());
        let content = fs::read(&other).unwrap();
        let index = fs::read(repo.join(".git/index")).unwrap();
        setup::configure(&space, url, "", "").unwrap();
        let cfg = load_store(&space).unwrap().unwrap();
        fs::write(space.join("local.md"), "new note").unwrap();
        let context = GitSyncContext::default();
        let request = GitSyncRunRequest {
            approval: Some(preview(&space, &cfg, &context).unwrap()),
            context,
            mode: GitSyncRunMode::Manual,
            commit_message: None,
        };
        synchronize(&space, &cfg, &request, "notes", |_| {}).unwrap();
        assert_eq!(git(&["ls-files", "-u"]), unmerged);
        assert_eq!(fs::read(&other).unwrap(), content);
        assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
        assert_eq!(run_git(&bare, &["show", "HEAD:sibling.md"]).unwrap(), "base");
        assert_eq!(run_git(&bare, &["show", "HEAD:notes/local.md"]).unwrap(), "new note");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&other, space.join("linked.md")).unwrap();
            assert!(preview(&space, &cfg, &request.context).is_err());
        }
    }

    #[test]
    fn nested_space_isolated_from_parent_and_other_apps() {
        let _guard = crate::index::paths::test_index_root_lock();
        let lab = std::env::temp_dir().join(format!("atlas-spaces-{}", uuid::Uuid::new_v4()));
        crate::index::paths::init_test_index_root(lab.join("index"));
        let bare = lab.join("vault.git");
        let a = lab.join("device");
        let b = lab.join("peer");
        let root = a.join("personal/deep/My Notes");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&bare).unwrap();
        fs::create_dir_all(&b).unwrap();
        crate::index::paths::register_space(&root).unwrap();
        let url = bare.to_str().unwrap();
        let git = |dir: &Path, args: &[&str]| run_git(dir, args).unwrap();
        git(&bare, &["init", "--bare", "-b", "main"]);
        git(&a, &["init", "-b", "main"]);
        git(&a, &["remote", "add", "origin", url]);
        let commit = |dir: &Path| {
            git(dir, &["add", "-A"]);
            git(dir, &["-c", "user.name=Peer", "-c", "user.email=a@example.invalid", "commit", "-m", "change"]);
        };
        fs::write(a.join("other.md"), "original").unwrap();
        fs::write(root.join("note.md"), "original").unwrap();
        commit(&a);
        git(&a, &["push", "origin", "main"]);
        git(&b, &["clone", url, "."]);
        fs::write(a.join("unpublished.md"), "local only").unwrap();
        commit(&a);
        fs::write(a.join("other.md"), "staged").unwrap();
        git(&a, &["add", "other.md"]);
        fs::write(a.join("other.md"), "unstaged").unwrap();
        let head = git(&a, &["rev-parse", "HEAD"]);
        let index = fs::read(a.join(".git/index")).unwrap();
        let parent_config = fs::read(a.join(".git/config")).unwrap();
        setup::configure(&root, url, "Atlas Test", "atlas@example.invalid").unwrap();
        let mut config = load_store(&root).unwrap().unwrap();
        let sibling = a.join("work");
        fs::create_dir(&sibling).unwrap();
        crate::index::paths::register_space(&sibling).unwrap();
        setup::configure(&sibling, url, "Work Test", "work@example.invalid").unwrap();
        let second = load_store(&sibling).unwrap().unwrap();
        fs::write(sibling.join("new.md"), "work").unwrap();
        let ctx = GitSyncContext::default();
        fs::write(root.join("note.md"), "space only").unwrap();
        fs::write(root.join("new.md"), "new").unwrap();
        fs::write(root.join(".env"), "secret").unwrap();
        let review = preview(&root, &config, &ctx).unwrap();
        assert_eq!(review.files, ["new.md", "note.md"]);
        fs::write(b.join("other.md"), "remote sibling").unwrap();
        fs::write(b.join("personal/deep/My Notes/incoming.md"), "incoming").unwrap();
        commit(&b);
        git(&b, &["push", "origin", "main"]);
        let mut request = GitSyncRunRequest {
            approval: Some(review), context: ctx, mode: GitSyncRunMode::Manual, commit_message: None,
        };
        synchronize(&root, &config, &request, "first", |_| {}).unwrap();
        assert_eq!(fs::read_to_string(root.join("incoming.md")).unwrap(), "incoming");
        let (private, prefix) = history(&root, &config).unwrap();
        let path = format!("{prefix}note.md");
        assert!(super::super::git::file_history(&private, &path, 10).unwrap().contains("first"));
        assert_eq!(super::super::git::file_at_commit(&private, "HEAD", &path).unwrap(), "space only");
        assert_eq!(git(&bare, &["show", "main:other.md"]), "remote sibling");
        assert_eq!(git(&bare, &["show", "main:personal/deep/My Notes/note.md"]), "space only");
        assert_eq!(git(&bare, &["diff", "--name-only", "HEAD^", "HEAD"]),
            "personal/deep/My Notes/new.md\npersonal/deep/My Notes/note.md");
        assert!(run_git(&bare, &["show", "main:unpublished.md"]).is_err());
        let review = preview(&sibling, &second, &request.context).unwrap();
        assert_eq!(review.files, ["new.md"]);
        request.approval = Some(review);
        synchronize(&sibling, &second, &request, "other space", |_| {}).unwrap();
        assert_eq!(git(&bare, &["show", "main:work/new.md"]), "work");
        config.last_success_at_ms = Some(1);
        request.approval = None;
        request.mode = GitSyncRunMode::Auto;
        fs::remove_file(root.join("new.md")).unwrap();
        synchronize(&root, &config, &request, "delete", |_| {}).unwrap();
        assert!(run_git(&bare, &["show", "main:personal/deep/My Notes/new.md"]).is_err());
        git(&b, &["pull", "--ff-only", "origin", "main"]);
        fs::remove_file(b.join("personal/deep/My Notes/incoming.md")).unwrap();
        fs::write(b.join("personal/deep/My Notes/image.png"), [1, 2, 0, 4]).unwrap();
        commit(&b);
        git(&b, &["push", "origin", "main"]);
        synchronize(&root, &config, &request, "incoming deletion", |_| {}).unwrap();
        assert!(!root.join("incoming.md").exists());
        assert!(!root.join("image.png").exists());
        config.inclusions.include_non_markdown_files = true;
        synchronize(&root, &config, &request, "include images", |_| {}).unwrap();
        assert_eq!(fs::read(root.join("image.png")).unwrap(), [1, 2, 0, 4]);
        assert_eq!(fs::read_to_string(sibling.join("new.md")).unwrap(), "work");
        fs::write(b.join("personal/deep/My Notes/note.md"), "remote").unwrap();
        commit(&b);
        git(&b, &["push", "origin", "main"]);
        fs::write(root.join("note.md"), "local").unwrap();
        assert!(synchronize(&root, &config, &request, "conflict", |_| {}).unwrap_err().contains("note.md"));
        assert_eq!(fs::read_to_string(root.join("note.md")).unwrap(), "local");
        assert_eq!(git(&a, &["rev-parse", "HEAD"]), head);
        assert_eq!(fs::read(a.join(".git/index")).unwrap(), index);
        assert_eq!(fs::read(a.join(".git/config")).unwrap(), parent_config);
        assert_eq!(fs::read_to_string(a.join("other.md")).unwrap(), "unstaged");
        assert!(!root.join(".git").exists());
        git(&a, &["switch", "-c", "different"]);
        assert!(preview(&root, &config, &request.context).is_err());
    }
}
