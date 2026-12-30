use std::path::Path;
use super::{files::{changes, Tree}, run_git, GitSyncConfig, Space};
use super::super::types::GitSyncRunRequest;
use crate::note_mutation::SpaceChange;

impl Space<'_> {
    fn publish(&self, tip: &str, local: &Tree, remote: &Tree, outgoing: &[String], message: &str) -> Result<String, String> {
        let db = &self.private;
        run_git(db, &["read-tree", tip])?;
        for path in outgoing {
            let full = format!("{}{path}", self.prefix);
            if let Some(hash) = local.get(path) {
                let mode = if remote.contains_key(path) {
                    let entry = run_git(db, &["--literal-pathspecs", "ls-tree", tip, "--", &full])?;
                    if entry.starts_with("100755 ") { "100755" } else { "100644" }
                } else { "100644" };
                run_git(db, &["update-index", "--add", "--cacheinfo", mode, hash, &full])?;
            } else {
                run_git(db, &["--literal-pathspecs", "update-index", "--force-remove", "--", &full])?;
            }
        }
        let tree = run_git(db, &["write-tree"])?;
        let diff = run_git(db, &["diff-tree", "-r", "--no-renames", "--name-only", "-z", tip, &tree])?;
        if !diff.split_terminator('\0').eq(outgoing.iter().map(|name| format!("{}{name}", self.prefix))) {
            return Err("Outgoing changes differ from the reviewed space paths.".into());
        }
        run_git(db, &["commit-tree", &tree, "-p", tip, "-m", message])
    }
}

pub(in crate::git_sync) fn synchronize(root: &Path, config: &GitSyncConfig, request: &GitSyncRunRequest,
    message: &str, emit: impl Fn(SpaceChange)) -> Result<(), String> {
    let space = Space::checked(root, config)?;
    let _lock = space.lock()?;
    let context = &request.context;
    let db = &space.private;
    let base = space.baseline(config, context)?;
    let local = space.local(&base, config, context)?;
    let edits = changes(&base, &local);
    if config.last_success_at_ms.is_none() {
        let review = request.approval.as_ref().ok_or("Review the first space sync.")?;
        if review.remote != space.remote || review.branch != space.branch
            || review.head != Some(run_git(db, &["rev-parse", "HEAD"])?)
            || !review.files.iter().eq(edits.iter()) {
            return Err("The space changed. Review the first sync again.".into());
        }
    }
    for attempt in 0..3 {
        let tip = space.fetch()?;
        run_git(db, &["merge-base", "--is-ancestor", "HEAD", &tip])
            .map_err(|_| "The remote history was rewritten. Review this space before syncing.")?;
        let remote = space.tree(&tip, config, context)?;
        let incoming = changes(&base, &remote);
        for path in edits.intersection(&incoming) {
            if local.get(path) != remote.get(path) {
                return Err(format!("Both sides changed {path}. Resolve this note before syncing."));
            }
        }
        let outgoing = edits.difference(&incoming).cloned().collect::<Vec<_>>();
        Space::checked(root, config)?;
        let mut next = tip.clone();
        if !outgoing.is_empty() {
            next = space.publish(&tip, &local, &remote, &outgoing, message)?;
            Space::checked(root, config)?;
            super::check_origin(db, &space.remote)?;
            let dest = format!("{next}:refs/heads/{}", space.branch);
            if run_git(db, &["push", "--no-follow-tags", "--recurse-submodules=no", "origin", &dest]).is_err() {
                if attempt < 2 && space.fetch()? != tip {
                    continue;
                }
                return Err("Could not publish space changes. Check access and retry.".into());
            }
        }
        Space::checked(root, config)?;
        for path in incoming.difference(&edits) {
            space.apply(path, local.get(path), remote.get(path), &emit)?;
        }
        space.record(&next, config, context)?;
        return Ok(());
    }
    Err("Remote branch changed repeatedly. Retry sync.".into())
}
