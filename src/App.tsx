import { DragDropProvider } from "@dnd-kit/react";
import { LazyMotion, domMax } from "motion/react";
import { Suspense, lazy, useState } from "react";
import { AIConversationProvider } from "./components/ai/hooks/useRigChat";
import { AppShell } from "./components/app/AppShell";
import { AppProviders, useSpace } from "./contexts";
import type { InitialSpace } from "./lib/initialSpace";
import { holdStartupReveal } from "./lib/startupReveal";

const Onboarding = lazy(() =>
	holdStartupReveal(
		import("./components/onboarding/Onboarding").then((module) => ({
			default: module.Onboarding,
		})),
	),
);

interface WorkspaceProps {
	onboarding: boolean;
	onOnboardingChange: (onboarding: boolean) => void;
}

function Workspace({ onboarding, onOnboardingChange }: WorkspaceProps) {
	const { spacePath } = useSpace();
	return (
		<>
			<div className="contents" inert={onboarding}>
				{onboarding && spacePath === null ? null : (
					<AIConversationProvider key={spacePath ?? ""}>
						<DragDropProvider>
							<AppShell
								isOnboarding={onboarding}
								onRerunOnboarding={() => onOnboardingChange(true)}
							/>
						</DragDropProvider>
					</AIConversationProvider>
				)}
			</div>
			<Suspense fallback={null}>
				{onboarding ? <Onboarding onExited={() => onOnboardingChange(false)} /> : null}
			</Suspense>
		</>
	);
}

function App({ initialSpace }: { initialSpace: InitialSpace }) {
	const [onboarding, setOnboarding] = useState(initialSpace.showOnboarding);
	return (
		<LazyMotion features={domMax}>
			<AppProviders initialSpace={initialSpace}>
				<Workspace onboarding={onboarding} onOnboardingChange={setOnboarding} />
			</AppProviders>
		</LazyMotion>
	);
}

export default App;
