import { createContext, type ContextType } from "react";
import { matchesWorkspaceListShortcut, type Shortcut } from "../lib/shortcuts";
import { isMarkdownPath } from "./path";

type DeleteKeyEvent = Pick<KeyboardEvent, "altKey" | "ctrlKey" | "key" | "metaKey">;

export function isDeleteKey(event: DeleteKeyEvent): boolean {
	return (
		(event.key === "Delete" || event.key === "Backspace") &&
		!event.altKey &&
		!event.ctrlKey &&
		!event.metaKey
	);
}

export function isEditableTarget(target: EventTarget | null): boolean {
	return (
		target instanceof HTMLInputElement ||
		target instanceof HTMLTextAreaElement ||
		target instanceof HTMLSelectElement ||
		(target instanceof HTMLElement && target.isContentEditable)
	);
}

export const FileShortcutContext = createContext<
	((id: string) => Shortcut | null | undefined) | null
>(null);

export function fileShortcutAction(
	event: KeyboardEvent,
	getBinding: ContextType<typeof FileShortcutContext>,
	kind: "dir" | "file",
	path: string,
) {
	if (
		event.defaultPrevented ||
		event.repeat ||
		event.isComposing ||
		isEditableTarget(event.target)
	) {
		return null;
	}
	if (isDeleteKey(event)) return "delete";
	const rename = getBinding?.("rename-item");
	if (rename && matchesWorkspaceListShortcut(event, rename)) return "rename";
	if (kind === "file" && !isMarkdownPath(path)) return null;
	const remove = getBinding?.(kind === "dir" ? "delete-folder" : "delete-note");
	return remove && matchesWorkspaceListShortcut(event, remove) ? "delete" : null;
}
