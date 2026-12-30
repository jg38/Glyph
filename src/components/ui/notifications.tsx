import { Toaster as SileoToaster } from "sileo";

function Toaster() {
	return (
		<SileoToaster
			position="top-center"
			options={{
				duration: 5200,
				fill: "var(--atlas-toast-fill)",
				roundness: 14,
				autopilot: { expand: 180, collapse: 3600 },
				styles: {
					title: "atlasToastTitle",
					description: "atlasToastDescription",
					badge: "atlasToastBadge",
					button: "atlasToastButton",
				},
			}}
		/>
	);
}

export { Toaster };
