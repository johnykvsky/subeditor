# subnotepad vs. Sublime Text: Key Differences

subnotepad is heavily inspired by **Sublime Text** (alongside **Notepad++**), adopting Sublime's speed-first mindset, keyboard-centric workflow, non-modal Find/Replace bar, multi-cursor model, and JSONC configuration. However, the two editors are built for fundamentally different scopes.

This document outlines how **subnotepad** differs from **Sublime Text 4** in philosophy, architecture, performance, and feature set.

---

## 1. At-a-Glance Comparison

| Dimension | subnotepad | Sublime Text 4 |
|---|---|---|
| **Primary Goal** | Instant single-file viewer, log/config inspector & surgical text editor | Full-featured code editor & lightweight IDE platform |
| **License & Source** | **MIT** (100% Free & Open Source) | **Proprietary** ($99 commercial license; closed source) |
| **Implementation** | Pure **Rust** (`editor-core` + `editor-app`) | C++ core + embedded **Python 3.3 & 3.8** runtimes |
| **Install / Binary Size** | **~11.1 MB** single static-style binary | **~67.6 MB** application directory |
| **Process Model** | **1 process** (~19 threads at idle) | **4–7 processes** (`sublime_text` + `plugin_host`s + helpers, ~27–35 threads) |
| **Cold Startup (Empty)** | **~36 ms** | **~255 ms** *(even in `--safe-mode`)* |
| **Baseline Memory (PSS)** | **~32 MB** | **~73–99 MB** |
| **50 MB Log Open Time** | **~113 ms** (~89 MB PSS) | **~986 ms** (~175 MB PSS) |
| **Syntax Highlighting** | **Opt-in / Zero-Dependency** (`< 1 ms` & `~0.2 MB` cost when enabled; single-pass `O(N)` Rust scanner) | **Always-on** by default (eager regex lexer + background symbol indexing) |
| **Encoding Support** | **42 encodings** with statistical auto-detection (`chardetng`) & confirmation before a save that would lose characters | Encodings supported, heuristic fallback weaker |
| **Overview / Map** | **0-px Scrollbar Ticks** (Find matches, Smart Highlights, cursors) | **Minimap** pane (dedicated pixel column + viewport preview) |
| **Tab Pinning** | **Built-in** (pinned left, protected from `Ctrl+W`, session-persisted) | Not built-in |
| **Projects & Sidebar** | **Intentionally omitted** | Folder tree sidebar, `.sublime-project`, `Goto Anything` (`Ctrl+P`) |
| **Plugins & Scripting** | **Intentionally omitted** | Python API + Package Control ecosystem (LSP, Git, linters, etc.) |
| **Platforms** | Linux (Wayland & X11 native), macOS | Linux, macOS, Windows |

---

## 2. Core Philosophy & Scope

### Sublime Text: Code Editor & Project Workspace
Sublime Text is designed to be your all-day programming environment across multi-folder repositories. Even when opening a single scratch file, it initializes package archives, Python plugin hosts, syntax registries, symbol indexers, build systems, and project management infrastructure.

### subnotepad: Surgical File Editor & Log Inspector
subnotepad intentionally drops IDE and project-management features to excel as an **instant utility editor** — the GUI tool you launch from a terminal, file manager, or `$EDITOR` hook when you want zero friction:
- Inspecting multi-megabyte server logs or minified single-line JSON payloads.
- Editing system/application configs (`~/.config/...`, `/etc/...`) and `git commit` messages (`subnotepad -w`).
- Repairing legacy character encodings or line endings (`LF` / `CRLF` / `CR`) borrowed from Notepad++ workflows.
- Piping CLI command output directly into a scratch buffer (`journalctl -n 500 | subnotepad -`).

---

## 3. Architecture, Startup Speed & Memory Footprint

subnotepad separates a zero-GUI pure Rust engine (`crates/editor-core`, backed by a `ropey` B-tree text rope) from a minimal native pixel shell (`crates/editor-app`, built on `winit` + `softbuffer` + `cosmic-text`).

- **No Embedded Scripting Runtime:** Sublime spawns separate `plugin_host_33` and `plugin_host_38` processes at startup. subnotepad runs in **1 OS process** with zero background VMs or garbage collectors.
- **Event-Driven CPU Canvas:** subnotepad renders directly to an ARGB shared-memory framebuffer via `softbuffer` and `cosmic-text` (HarfBuzz font shaping), consuming **0% CPU at idle** and avoiding GPU context initialization overhead on cold launch.
- **Zero-Dependency `O(N)` Syntax Scanner:** Instead of embedding multi-megabyte regex grammar dumps, subnotepad defaults to plain-text mode (`"syntax_highlighting": false`) and uses a built-in single-pass Rust tokenizer with 4-byte line-state checkpoints (`< 1 ms` and `~0.2 MB` overhead when enabled), tailored first-class for config & data formats (`INI / Config`, `*.sample`, `JSON` / `JSONC`, `YAML`, `TOML`, `Shell / Env`, `Markdown`, `XML / HTML`) and common languages.
- **Large-File Performance Guard:** Above a configurable threshold (`large_file_threshold_mb`, default `20 MB`), subnotepad automatically disables syntax highlighting, word wrap, and smart token highlighting, pairing with horizontal visible-column windowing so multi-megabyte single-line files remain responsive (**~61 ms** for a 5 MB 1-line JSON file vs. **~770 ms** in Sublime Text).

*(See [README.md](README.md#benchmarks-vs-sublime-text-4) for full head-to-head benchmark tables.)*

---

## 4. Features Where subnotepad Goes Beyond Stock Sublime Text

By blending Notepad++ ergonomics into a fast editor interface, subnotepad includes several built-in capabilities that Sublime Text lacks out of the box:

1. **Statistical Encoding Detection & Lossy Save Protection**
   - Automatically detects BOMs (`UTF-8`, `UTF-16 LE/BE`, `UTF-32 LE/BE`) *and* statistically identifies legacy non-UTF-8 files via `chardetng` across **42 encodings** (Windows-1250..1258, ISO-8859-1..16, KOI8-R/U, Shift-JIS, EUC-JP, ISO-2022-JP, GBK/GB18030, Big5, EUC-KR, Mac Roman/Cyrillic, Windows-874).
   - Holds back a save if some characters can't be represented in the target legacy encoding; nothing is written unless you repeat the save to confirm.
   - Left-click the status bar encoding badge to **Reopen with Encoding**; right-click to **Save with Encoding**.
2. **Native Tab Pinning**
   - Tabs can be pinned via the right-click tab context menu. Pinned tabs stay grouped on the left, are protected against accidental `Ctrl+W` closure, and persist across restarts.
3. **Zero-Width Whole-File Scrollbar Ticks**
   - Rather than sacrificing horizontal viewport width to a Minimap, subnotepad renders Find matches, Smart Highlights (other occurrences of the selected token), and cursor positions directly inside the scrollbar track at 0 px extra width.
4. **Simpler, Flat Configuration**
   - Everything is controlled by two human-readable JSONC files in `~/.config/subnotepad/` (`settings.json` and `keymap.json`) with live hot-reload on save — no `.sublime-package` zip overrides, nested `Packages/User/` hierarchies, or per-platform keymap filename splits.

---

## 5. Features Sublime Text Has That subnotepad Intentionally Omits

To keep binary size small, startup instantaneous, and complexity low, subnotepad explicitly skips the following Sublime Text subsystems:

- **Project & Workspace Management:** No folder tree sidebar, `.sublime-project` / `.sublime-workspace` files, or `Ctrl+P` (`Goto Anything`) fuzzy file switching across directories.
- **Code Intelligence & Indexing:** No background workspace symbol crawler, `Goto Definition` (`F12`), `Goto Symbol` (`Ctrl+R` / `Ctrl+Shift+R`), auto-complete popup, or snippets.
- **Plugin API & Package Control:** No Python/Lua/WASM extension host, third-party packages, or LSP client integration.
- **Build Systems & Integrated Git:** No `Ctrl+B` build runners, error-capturing output panels, inline Git diff gutter markers, or status bar Git branch badges.
- **Split Panes, Minimap & Code Folding:** Single-pane tabbed layout without multi-column/grid splits, Clone View, Minimap, or code/indentation folding.
- **Macros & Bookmarks:** No keystroke macro recording/playback or line bookmarking.

---

## 6. Familiar Ground: Shared Workflows with Sublime Text

If you already have Sublime Text muscle memory, most day-to-day single-file workflows work identically in subnotepad:

- **Command Palette (`Ctrl+Shift+P`):** Fuzzy-search all commands, encodings, line endings, themes, syntaxes, and recent files.
- **Sublime-Style Find & Replace (`Ctrl+F` / `Ctrl+H`):** Non-modal bottom bar, multi-line inputs (`Shift+Enter`), regex with capture groups/lookaround, *In Selection*, **Preserve Case** replacement (`foo`→`bar`, `Foo`→`Bar`, `FOO`→`BAR`), and **Find All → Multi-Cursor** (`Alt+Enter`).
- **Multi-Cursor & Box Selection:** `Ctrl+Click` carets, `Ctrl+D` (add next occurrence), `Ctrl+K, Ctrl+D` (skip next), `Alt+F3` (select all occurrences), `Alt+Drag` / `Alt+Shift+Arrows` column selection, and smart 1-to-1 multi-line paste.
- **Line Manipulation Shortcuts:** `Ctrl+Shift+D` (duplicate), `Ctrl+Shift+K` (delete line), `Ctrl+Shift+Up/Down` (move lines), `Ctrl+]` / `Ctrl+[` (indent/unindent).
- **Authentic Classic Color Schemes:** Ships with familiar Sublime palettes including *Dark (Mariana)*, *Dark (Monokai)*, *Dark (Solarized)*, *Light (Clean)*, and *Light (Solarized)*.
- **Hot Exit & CLI Ergonomics:** Session persistence across restarts without forced save dialogs, `file:line:col` CLI opening, `stdin` piping (`-`), single-instance IPC (`-n` for new window), and `-w` / `--wait` for `$EDITOR`.
