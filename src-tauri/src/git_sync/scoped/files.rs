use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{run_git, run_git_maybe, GitSyncConfig, GitSyncContext, Space};
use super::super::git::{run_command_raw, run_git_owned};
use crate::{index, io_atomic, note_mutation::SpaceChange, paths, utils};

pub(super) type Tree = BTreeMap<String, String>;

pub(super) fn changes(base: &Tree, next: &Tree) -> BTreeSet<String> {
    base.keys().chain(next.keys())
        .filter(|key| base.get(*key) != next.get(*key)).cloned().collect()
}

fn allowed(path: &str, config: &GitSyncConfig, context: &GitSyncContext) -> bool {
    !path.split('/').any(|part| part.starts_with('.'))
        && super::super::safety::included(path, config, context)
}

fn checked_file(root: &Path, path: &str) -> Result<PathBuf, String> {
    if path.contains(['\\', '�']) || path.split('/').any(|part| part.is_empty() || part.starts_with('.')) {
        return Err(format!("Invalid space path: {path}"));
    }
    let file = paths::join_under(root, Path::new(path))?;
    for ancestor in file.ancestors().take_while(|p| *p != root) {
        if ancestor.is_symlink() || ancestor.join(".git").exists() {
            return Err(format!("Linked path or nested repository: {path}"));
        }
    }
    if file.exists() && !file.is_file() {
        return Err(format!("Expected a regular file: {path}"));
    }
    Ok(file)
}

const FILES_VERSION: u32 = 1;

#[derive(serde::Deserialize, serde::Serialize)]
struct SyncedFiles {
    version: u32,
    head: String,
    paths: BTreeSet<String>,
}

impl Space<'_> {
    pub(super) fn baseline(&self, config: &GitSyncConfig, context: &GitSyncContext) -> Result<Tree, String> {
        let mut tree = self.tree("HEAD", config, context)?;
        let path = self.private.join(".git/atlas-files.json");
        if path.try_exists().map_err(|e| e.to_string())? {
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            let saved: SyncedFiles = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if saved.version != FILES_VERSION || saved.head != run_git(&self.private, &["rev-parse", "HEAD"])? {
                return Err("The last space sync was interrupted. Review the private Git state.".into());
            }
            tree.retain(|name, _| saved.paths.contains(name));
        } else if config.last_success_at_ms.is_some() {
            return Err("Missing space sync baseline.".into());
        }
        Ok(tree)
    }

    pub(super) fn record(&self, next: &str, config: &GitSyncConfig, context: &GitSyncContext) -> Result<(), String> {
        let files = SyncedFiles {
            version: FILES_VERSION,
            head: next.to_owned(),
            paths: self.tree(next, config, context)?.into_keys().collect(),
        };
        let path = self.private.join(".git/atlas-files.json");
        let bytes = serde_json::to_vec(&files).map_err(|e| e.to_string())?;
        io_atomic::write_atomic(&path, &bytes).map_err(|e| e.to_string())?;
        run_git(&self.private, &["update-ref", "HEAD", next])?;
        Ok(())
    }

    pub(super) fn tree(&self, rev: &str, config: &GitSyncConfig, context: &GitSyncContext) -> Result<Tree, String> {
        let raw = run_git(&self.private, &["--literal-pathspecs", "ls-tree", "-r", "-z", rev, "--", &self.prefix])?;
        let mut tree = Tree::new();
        for entry in raw.split_terminator('\0') {
            let (meta, full) = entry.split_once('\t').ok_or("Invalid tree entry")?;
            let path = full.strip_prefix(&self.prefix).ok_or("Path outside space")?;
            if !allowed(path, config, context) {
                continue;
            }
            let hash = meta.strip_prefix("100644 blob ").or_else(|| meta.strip_prefix("100755 blob "))
                .ok_or("Unsupported link or submodule in space")?;
            tree.insert(path.to_string(), hash.to_string());
        }
        Ok(tree)
    }

    pub(super) fn local(&self, base: &Tree, config: &GitSyncConfig, context: &GitSyncContext) -> Result<Tree, String> {
        if !run_git(self.root, &["diff", "--cached", "--no-renames", "--name-only", "-z", "--", "."])?.is_empty() {
            return Err("Resolve or unstage changes within this space before syncing.".into());
        }
        let tracked = run_git(self.root, &["ls-files", "-t", "-z", "--", "."])?;
        if tracked.split_terminator('\0').any(|entry| entry.starts_with("S ")) {
            return Err("The space contains files excluded by sparse checkout.".into());
        }
        let raw = run_git(self.root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "."])?;
        let mut names = base.keys().cloned().collect::<BTreeSet<_>>();
        names.extend(raw.split_terminator('\0').filter(|path| allowed(path, config, context)).map(String::from));
        let mut files = Vec::new();
        for name in names {
            let file = checked_file(self.root, &name)?;
            match file.try_exists() {
                Ok(true) => files.push((name, file)),
                Ok(false) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        let mut tree = Tree::new();
        for group in files.chunks(64) {
            let mut args = vec!["hash-object".into(), "-w".into(), "--no-filters".into(), "--".into()];
            args.extend(group.iter().map(|(_, file)| file.to_string_lossy().into_owned()));
            let hashes = run_git_owned(&self.private, args)?;
            if hashes.lines().count() != group.len() {
                return Err("Incomplete local snapshot.".into());
            }
            for ((path, _), hash) in group.iter().zip(hashes.lines()) {
                tree.insert(path.clone(), hash.to_string());
            }
        }
        Ok(tree)
    }

    pub(super) fn apply(&self, path: &str, before: Option<&String>, next: Option<&String>,
        emit: &impl Fn(SpaceChange)) -> Result<(), String> {
        let file = checked_file(self.root, path)?;
        let markdown = utils::is_markdown_path(&file);
        let bytes = if let Some(hash) = next {
            let mut command = Command::new("git");
            command.current_dir(&self.private).args(["cat-file", "blob", hash]);
            let (ok, bytes, _) = run_command_raw(command)?;
            if !ok || (markdown && std::str::from_utf8(&bytes).is_err()) {
                return Err(format!("Cannot read incoming file: {path}"));
            }
            Some(bytes)
        } else { None };
        let current = if file.try_exists().map_err(|e| e.to_string())? {
            Some(run_git(&self.private, &["hash-object", "--no-filters", "--", file.to_str().ok_or("Invalid path")?])?)
        } else { None };
        if current.as_ref() != before {
            return Err(format!("Changed while syncing: {path}"));
        }
        let space = self.root.to_string_lossy();
        if let Some(data) = bytes {
            if before.is_none() {
                if run_git_maybe(self.root, &["check-ignore", "--", path])?.is_some() {
                    return Err(format!("Incoming path is ignored: {path}"));
                }
                if !io_atomic::write_atomic_create_new(&file, &data).map_err(|e| e.to_string())? {
                    return Err(format!("File already exists: {path}"));
                }
            } else {
                io_atomic::write_atomic(&file, &data).map_err(|e| e.to_string())?;
            }
            let result = if markdown {
                index::index_note(self.root, path, std::str::from_utf8(&data).map_err(|e| e.to_string())?)
            } else { Ok(()) };
            emit(if before.is_some() { SpaceChange::content(space, path) } else { SpaceChange::create(space, path) });
            result
        } else {
            std::fs::remove_file(file).map_err(|e| e.to_string())?;
            let result = if markdown { index::remove_note(self.root, path) } else { Ok(()) };
            emit(SpaceChange::remove(space, path, false));
            result
        }
    }
}
