import { describe, expect, it } from "vite-plus/test";
import { canShowGitHistory, getGitSyncPresentation } from "./gitSyncUi";
import type { GitSyncStatus } from "./tauri";

function makeStatus(overrides: Partial<GitSyncStatus> = {}): GitSyncStatus {
	return {
		git_installed: true,
		configured: true,
		repo_detected: true,
		repo_root_matches_space: true,
		unsupported_parent_repo: false,
		space_prefix: null,
		repo_mode: "adopted_existing_repo",
		remote_url: "https://example.com/notes/atlas",
		branch: "main",
		enabled: true,
		paused: false,
		auto_sync_prompted: true,
		prompt_for_commit_message: false,
		phase: "idle",
		is_syncing: false,
		interval_minutes: 10,
		conflict_policy: "local_wins",
		inclusions: {
			include_templates: true,
			include_attachments: false,
			include_non_markdown_files: false,
		},
		last_success_at_ms: null,
		last_attempted_at_ms: null,
		last_error: null,
		consecutive_auto_sync_failures: 0,
		detected_remote_url: "https://example.com/notes/atlas",
		detected_branch: "main",
		local_change_count: 3,
		ahead_count: 1,
		behind_count: 0,
		preflight_issue: null,
		conflict_risk: null,
		message: null,
		...overrides,
	};
}

describe("gitSyncUi", () => {
	it("enables history and sync for a connected parent folder only", () => {
		const status = makeStatus({
			repo_root_matches_space: false,
			space_prefix: "work/my notes/",
			repo_mode: "parent_space",
		});
		expect(canShowGitHistory(status)).toBe(true);
		expect(getGitSyncPresentation(status).canSyncNow).toBe(true);
		expect(canShowGitHistory({ ...status, repo_mode: null, configured: false })).toBe(false);
		expect(getGitSyncPresentation({ ...status, unsupported_parent_repo: true }).canSyncNow).toBe(
			false,
		);
	});
	it("allows retry after a failed push but blocks unresolved overlaps", () => {
		const status = makeStatus({ configured: true, last_error: "Push failed" });
		expect(getGitSyncPresentation(status).canSyncNow).toBe(true);
		expect(getGitSyncPresentation({ ...status, conflict_risk: "note.md" }).canSyncNow).toBe(false);
	});
	it("maps syncing state to a non-blocking message", () => {
		const presentation = getGitSyncPresentation(
			makeStatus({
				is_syncing: true,
				phase: "pushing",
				message: "Pushing to remote",
			}),
		);

		expect(presentation.tone).toBe("syncing");
		expect(presentation.triggerLabel).toBe("Syncing");
		expect(presentation.supportingCopy).toContain("keep working");
	});

	it("disables manual sync when a preflight issue exists", () => {
		const presentation = getGitSyncPresentation(
			makeStatus({
				preflight_issue: "Detached HEAD",
			}),
		);

		expect(presentation.tone).toBe("error");
		expect(presentation.canSyncNow).toBe(false);
		expect(presentation.issueText).toBe("Detached HEAD");
	});

	it("shows paused repos as resumable", () => {
		const presentation = getGitSyncPresentation(
			makeStatus({
				paused: true,
				enabled: true,
			}),
		);

		expect(presentation.tone).toBe("paused");
		expect(presentation.showResume).toBe(true);
	});
});
