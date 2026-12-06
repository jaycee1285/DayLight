---
id: editor-page
kind: ui-surface
authority:
  - editor-view-state
  - dirty-tracking
  - file-open-save
mutates:
  - markdown-store
  - ferrite-state-bridge
observes:
  - milkdown-adapter
  - editor-toolbar
  - editor-reading-drawer
  - layout-shell
persists_to:
  - filesystem (via writeTextFile / updateTaskWithBody)
  - filesystem (.ferrite/state.json via ferrite-state-bridge)
  - localStorage (daylight-editor-path)
depends_on:
  - milkdown-adapter
  - editor-toolbar
  - markdown-store
  - frontmatter-parser
staleness_risks:
  - dirty flag vs actual editor content divergence
  - stale build cache after CSS/structural changes
entrypoints:
  - src/routes/editor/+page.svelte
---

# Editor Page

## Purpose
Full-screen markdown editor route (`/editor`). Three-view flow: file browser → WYSIWYG editor → preview. Owns dirty state, unsaved-changes guarding, file open/save, and the floating save FAB.

## Scope of Touch
Safe to edit:
- UI layout, toolbar wiring, dialog styling
- File browser integration, new note creation
- Save logic for non-task files

Risky to edit:
- `saveTaskFileIfManaged()` — routes saves through markdown-store for task files; changing this affects task data integrity
- `mountEditor()` lifecycle — milkdown init is async and order-sensitive
- `beforeunload` / dirty guard — removing breaks the unsaved-changes safety net

### Reading fly-in (2026-12-04)

`src/lib/editor/ReadingDrawer.svelte` owns the reading tools: a 26 × 30 px
left-chevron handle on the right edge, 60% down the viewport, opening Search
and Headings tabs. It is present whenever a document is open, in editing and
preview. Ctrl/Cmd+M toggles it without switching modes; Ctrl/Cmd+F opens search.
The old Save/Back bottom sheet is removed.
Opening the panel does not focus the search input or summon the keyboard.

The route passes the active surface: Milkdown host, raw textarea, or preview
root, plus the current working Markdown as a revision signal. DOM ranges and
h1–h6 elements provide search and headings for Milkdown and preview. A mutation
observer handles asynchronous Milkdown mounting and live edits. Raw extended-table
files use literal text offsets and source headings; a disposable text mirror
measures wrapped-line positions, and selection/scrolling never dispatch input
or rewrite the source. Neither path changes dirty state, files, or undo history.
Switching modes rebuilds navigation targets and preserves the drawer. Closing a
file resets it. The visual viewport keeps the handle at 60% and caps the panel
to the remaining 40% above the keyboard. Switching to preview still blurs the
editing surface so Android can dismiss the keyboard.

## Authority Notes
- **Browser lifecycle resolution**: `vite.config.ts` preserves Vite's
  `defaultClientConditions`. The installed vite-plugin-svelte v4 supplies only
  `svelte`; with Vite 6 this drops `browser` and resolves lifecycle imports to
  Svelte's server implementation. On the Pixel 9a this made the drawer's
  `onDestroy()` throw while entering the editor, freezing Svelte's DOM updates
  on the old file list with “Opening…” still visible. Inspect a production
  build when validating this seam; the isolated UI harness explicitly supplies
  browser conditions and cannot detect this configuration regression.
- **Dirty state**: authoritative. Derived from `currentMarkdown !== originalContent`.
- **File-open failures**: `openFile()` is shared by the directory browser and
  recents. It shows the file being opened, limits path resolution and text reads to 10
  seconds, and presents the caught error/stack in the route. Failure returns to
  the browser and releases the opening guard so another tap can retry. A file
  read failure must never be console-only: it otherwise looks like a dead tap.
- **File content**: the editor holds the in-flight version. On save, either writes directly to disk (generic files) or delegates to markdown-store (task files).
- **View state** (`browser`/`editor`/`preview`): local to this component, not persisted.

## Links
- [Milkdown Adapter](milkdown-adapter.md)
- [Editor Toolbar](editor-toolbar.md)
- [Layout Shell](layout-shell.md)
- [Markdown Store](markdown-store.md)
