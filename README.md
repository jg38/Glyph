# Atlas

![Atlas](public/atlas.png)

Offline-first Markdown notes for Apple Silicon Macs. Atlas Dev uses its own application identifier and does not register file or URL handlers.

## Features

- **Plain Markdown on disk** — every note is a `.md` file in a folder you choose. Open it in any other editor, back it up however you like, leave whenever you want.
- **Rich editor or raw source** — a WYSIWYG editor with tables, task lists, callouts, math (KaTeX), Mermaid diagrams, and code highlighting, plus a CodeMirror source mode with optional Vim keybindings.
- **Fast local search** — a SQLite index keeps search and navigation instant without your notes leaving your Mac.
- **Spaces** — keep separate folders of notes, each in its own window.
- **Tasks** — checklists across all your notes, collected in one place.
- **Databases** — table views over your notes and their properties.
- **Connections** — a graph of how your notes link together.
- **Daily notes & Quick Note** — capture first, organize later.
- **Excalidraw drawings** — sketch diagrams right next to your notes.
- **Export** — print or export any note to PDF or Word.
- **Git sync** — optionally sync a space through your own Git remote.
- **Optional AI** — chat with your notes using OpenAI, Anthropic, Gemini, OpenRouter, Ollama, or any OpenAI-compatible endpoint, or drive coding agents such as Claude Code and Codex from inside Atlas.
- **Themes** — dozens of built-in light and dark themes, including Catppuccin, Gruvbox, Solarized, and Rose Pine.
- **Localized** — English, German, Spanish, French, Japanese, Korean, Polish, and Brazilian Portuguese.

## Your data

- **Notes** are ordinary Markdown files in the folder you opened as a space.
- **Space metadata** (settings, AI history and API keys, caches) lives in a `.atlas/` folder inside that space.
- **The search index** lives in Atlas's Application Support folder. It is derived entirely from your notes and is safe to delete — Atlas rebuilds it.

Atlas has no cloud service and no account. Nothing leaves your Mac unless you turn on a feature that needs the network: AI requests go directly to the provider you configure and Git sync talks to your own remote. Local builds are updated manually by rebuilding from source.

## Build from source

Use Node.js 24, pnpm 10.28.2, stable Rust and the Xcode Command Line Tools. From the repository root, install dependencies once and build each edition separately.

```bash
pnpm install --frozen-lockfile
pnpm tauri build --bundles app -- --locked
pnpm tauri build --config src-tauri/tauri.dev.conf.json --bundles app -- --locked
```

For a checkout with the local sandbox installed, use `bash .sandbox.local/build.sh` and `bash .sandbox.local/runtime/build.sh` instead. The scripts sign and verify both bundles.

## Data and license

This fork uses its own metadata and index formats. Test with copies of notes. Old metadata, saved identifiers and embedded editor markers are not migrated.

Based on [the original project by Karat Sidhu](https://github.com/SidhuK/Glyph). Distributed under the [GNU AGPL v3](LICENSE).
