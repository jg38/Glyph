const isDevBuild = import.meta.env.DEV || import.meta.env.VITE_ATLAS_DEV === "1";

export const appName = isDevBuild ? "Atlas Dev" : "Atlas";
export const appIcon = isDevBuild ? "/atlas-dev.png" : "/atlas.png";
