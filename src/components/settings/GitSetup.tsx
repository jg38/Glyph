import { useMutation } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { extractErrorMessage } from "../../lib/errorUtils";
import { invoke, type GitSyncStatus } from "../../lib/tauri";
import { Button } from "../ui/shadcn/button";
import { Input } from "../ui/shadcn/input";
import { SettingsRow } from "./SettingsScaffold";

export function GitSetup({
	status,
	refresh,
}: {
	status: GitSyncStatus;
	refresh: () => Promise<void>;
}) {
	const { t } = useTranslation();
	const [remote, setRemote] = useState(status.detected_remote_url ?? "");
	const [name, setName] = useState("");
	const [email, setEmail] = useState("");
	const setup = useMutation({
		mutationFn: async (action: "connect" | "init" | "clone") => {
			if (action === "clone") return invoke("git_sync_clone", { remote: remote.trim() });
			await invoke("git_sync_setup", {
				remote: action === "init" ? "" : remote.trim(),
				name,
				email,
			});
			await refresh();
			return null;
		},
	});
	const disabled = setup.isPending || status.is_syncing;
	return (
		<SettingsRow
			label={t("gitSync.setup.title")}
			description={status.space_prefix ? t("gitSync.setup.parent") : t("gitSync.setup.help")}
			stacked
			interactive={false}
		>
			<div className="grid w-full gap-2">
				<Input
					aria-label={t("gitSync.remote")}
					placeholder="https://github.com/team/notes.git"
					autoComplete="off"
					value={remote}
					readOnly={Boolean(status.space_prefix)}
					disabled={disabled}
					onChange={(event) => setRemote(event.target.value)}
				/>
				<div className="flex gap-2">
					<Input
						aria-label={t("gitSync.setup.name")}
						placeholder={t("gitSync.setup.name")}
						value={name}
						disabled={disabled}
						onChange={(event) => setName(event.target.value)}
					/>
					<Input
						type="email"
						aria-label={t("gitSync.setup.email")}
						placeholder={t("gitSync.setup.email")}
						value={email}
						disabled={disabled}
						onChange={(event) => setEmail(event.target.value)}
					/>
				</div>
				<div className="settingsActions flex-wrap">
					{!status.repo_root_matches_space && !status.detected_remote_url && (
						<Button
							type="button"
							variant="ghost"
							disabled={disabled || Boolean(remote.trim())}
							onClick={() => setup.mutate("init")}
						>
							{t("gitSync.setup.init")}
						</Button>
					)}
					{!status.space_prefix && (
						<Button
							type="button"
							variant="secondary"
							disabled={disabled || !remote.trim()}
							onClick={() => setup.mutate("clone")}
						>
							{t("gitSync.setup.clone")}
						</Button>
					)}
					<Button
						type="button"
						disabled={
							disabled || !remote.trim() || Boolean(status.space_prefix && !status.detected_branch)
						}
						onClick={() => setup.mutate("connect")}
					>
						{t("gitSync.setup.connect")}
					</Button>
				</div>
				{setup.error && (
					<div role="alert" className="settingsError">
						{extractErrorMessage(setup.error)}
					</div>
				)}
				{setup.data && <div role="status">{t("gitSync.setup.cloned", { path: setup.data })}</div>}
			</div>
		</SettingsRow>
	);
}
