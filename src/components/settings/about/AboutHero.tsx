import { appIcon, appName } from "@/lib/appBrand";
import { HugeiconsIcon } from "@/components/HugeiconsIcon";
import { Copy01Icon } from "@hugeicons/core-free-icons";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { extractErrorMessage } from "../../../lib/errorUtils";
import type { AppInfo } from "../../../lib/tauri";
import { toast } from "../../../lib/toast";
import { AboutDeveloperCard } from "./AboutDeveloperCard";

const DEV_NAME_SUFFIX = " Dev";
const DEVELOPER_CARD_ID = "about-developer-card";

export function AboutHero({ appInfo }: { appInfo: AppInfo | null }) {
	const { t } = useTranslation("settings.general");
	const [showDeveloper, setShowDeveloper] = useState(false);
	const fullName = appInfo?.name ?? appName;
	const isDevBuild = fullName.endsWith(DEV_NAME_SUFFIX);
	const name = isDevBuild ? fullName.slice(0, -DEV_NAME_SUFFIX.length) : fullName;
	const version = appInfo?.version ?? "";

	const copyVersion = () => {
		navigator.clipboard.writeText(version).then(
			() => toast.success(t("about.versionCopied")),
			(error: unknown) =>
				toast.error(t("about.copyVersionFailed"), { description: extractErrorMessage(error) }),
		);
	};

	return (
		<>
			<section className="aboutHero" aria-labelledby="about-title">
				<div className="aboutHeroBody">
					<img
						src={`${appIcon}?v=${version || "dev"}`}
						alt=""
						className="aboutLogo"
						aria-hidden="true"
					/>
					<h2 id="about-title" className="aboutAppName">
						{name}
						{isDevBuild ? <span className="aboutDevBadge">{t("about.devBadge")}</span> : null}
					</h2>
					{version ? (
						<button
							type="button"
							className="aboutVersionChip"
							title={t("about.copyVersion")}
							aria-label={`${t("about.copyVersion")}: ${version}`}
							onClick={copyVersion}
						>
							{version}
							<HugeiconsIcon icon={Copy01Icon} size="var(--icon-sm)" aria-hidden="true" />
						</button>
					) : null}
					<p className="aboutTagline">
						{t("about.tagline.first")}
						<br />
						{t("about.tagline.second")}
					</p>
				</div>
				<footer className="aboutHeroFooter">
					<button
						type="button"
						className="aboutCredit"
						aria-expanded={showDeveloper}
						aria-controls={DEVELOPER_CARD_ID}
						onClick={() => setShowDeveloper((open) => !open)}
					>
						{t("about.developer.madeBy")} <span className="aboutCreditName">Karat Sidhu</span>
					</button>
				</footer>
			</section>
			{showDeveloper ? <AboutDeveloperCard id={DEVELOPER_CARD_ID} /> : null}
		</>
	);
}
