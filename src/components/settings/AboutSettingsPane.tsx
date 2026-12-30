import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { invoke } from "../../lib/tauri";
import { extractErrorMessage } from "../../lib/errorUtils";
import { SettingsRow, SettingsSection, SettingsToggle } from "./SettingsScaffold";
import { AboutHero } from "./about/AboutHero";
import { useDeveloperMode } from "./useDeveloperMode";

export function AboutSettingsPane() {
	const { t } = useTranslation("settings.general");
	const developerMode = useDeveloperMode();
	const { data: appInfo, isError } = useQuery({
		queryKey: ["app-info"],
		queryFn: () => invoke("app_info"),
		staleTime: Infinity,
	});

	return (
		<div className="settingsPane aboutPane">
			{isError ? <div className="settingsError">{t("about.errors.loadInfoFailed")}</div> : null}
			<div className="settingsGrid">
				<AboutHero appInfo={appInfo ?? null} />
				<SettingsSection title={t("about.developerMode.sectionTitle")}>
					{developerMode.save.error ? (
						<div className="settingsError">{extractErrorMessage(developerMode.save.error)}</div>
					) : null}
					<SettingsRow
						label={t("about.developerMode.label")}
						description={t("about.developerMode.description")}
						searchId="about-developer-mode"
					>
						<SettingsToggle
							checked={developerMode.enabled}
							disabled={!developerMode.loaded || developerMode.save.isPending}
							ariaLabel={t("about.developerMode.ariaLabel")}
							onCheckedChange={(checked) => developerMode.save.mutate(checked)}
						/>
					</SettingsRow>
				</SettingsSection>
			</div>
		</div>
	);
}
