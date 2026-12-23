# subnotepad

A blazing-fast, lightweight desktop text editor written in **Rust**, inspired by the best parts of **Sublime Text** and **Notepad++**.

Built specifically for **instant file viewing, log/config inspection, and surgical text editing** — without project management bloat, background indexers, or heavy scripting runtimes.

[![CI](https://github.com/johnykvsky/subeditor/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/johnykvsky/subeditor/actions/workflows/ci.yml)
![Version](https://img.shields.io/badge/version-v0.0.8-brightgreen)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue)](LICENSE)
![Rust 1.92+](https://img.shields.io/badge/Rust-1.92%2B-orange)
![Platforms](https://img.shields.io/badge/Platforms-Linux%20%7C%20macOS-lightgrey)

---

![Screenshot](subnotepad.jpg)

---

## Highlights

- **Non-Blocking Background I/O & Search** — Files ≥ 256 KB open on a streaming worker thread (256 KB chunks, incremental decode + EOL normalization straight into the rope, live `Loading 42%` status, cancelled if you close the tab); `Ctrl+S` snapshots the buffer in O(1) and writes it off-thread via a temp file + atomic rename while you keep typing (edits made mid-save correctly stay unsaved); Find and Smart Highlighting scan an O(1) rope snapshot on a cancellable worker that aborts stale queries as soon as you type the next character.
- **Instant Cold Startup (~36 ms)** — Custom minimal ARGB canvas (`winit` + `softbuffer` + `cosmic-text`) with event-driven 0% idle CPU rendering and HiDPI fractional scaling (Wayland, X11 & macOS).
- **Large File & Long Line Ready** — Backed by a B-tree rope (`ropey`) with zero-copy UTF-8 loading, a configurable large-file guard, and horizontal visible-column windowing (opens a **50 MB / 440k-line** log in **~113 ms** and a **5 MB single-line minified JSON** in **~61 ms**).
- **First-Class Encoding & Line Endings** — Automatic BOM + statistical (`chardetng`) encoding detection, **Reopen with Encoding**, and **Save with Encoding** across **42 encodings** (UTF-8, UTF-8 BOM, UTF-16 LE/BE, UTF-32 LE/BE, Windows-1250..1258, ISO-8859-1..16, KOI8-R/U, Mac Roman/Cyrillic, Shift-JIS, EUC-JP, ISO-2022-JP, GBK, GB18030, Big5, EUC-KR, Windows-874), plus `LF` / `CRLF` / `CR` conversion.
- **Sublime-Style Find & Replace** — Non-modal bottom bar (`Ctrl+F` / `Ctrl+H`), multi-line inputs (`Shift+Enter`), live match highlighting & match counter (`3 of 42`), Regex (with lookaround/backreference support), Case Sensitive, Whole Word, Wrap, In Selection, **Preserve Case** (`foo`→`bar`, `Foo`→`Bar`, `FOO`→`BAR`), **Find All → Multi-Cursor** (`Alt+Enter`), search history, and single-step Undo for *Replace All*.
- **Multi-Cursor & Rectangular Selection** — `Ctrl+Click` carets, `Ctrl+D` (add next), `Ctrl+K, Ctrl+D` (skip next), `Alt+F3` (select all occurrences), `Alt+Drag` / Middle-drag / `Alt+Shift+Arrows` column box selection, smart 1-to-1 line multi-cursor paste, and an Overwrite/Insert toggle (`Ins`).
- **Whole-File Scrollbar Ticks** — Subtle 0-px-overhead markers inside the scrollbar track showing all Find matches, Smart Highlights, and cursor positions across the entire file.
- **JSONC Configuration with Live Hot-Reload** — Configure everything via `settings.json` and `keymap.json` in the config directory (`~/.config/subnotepad/` on Linux, `~/Library/Application Support/subnotepad/` on macOS; `//` comments supported). Saving reloads settings, fonts, keybindings, and themes immediately.
- **Single-Instance CLI, `stdin` Piping & `$EDITOR` Wait Mode** — Opens files (`file:line:col`) as tabs in your existing window over a Unix domain socket (`-n` for a standalone window), accepts piped terminal output (`dmesg | subnotepad -`), and supports `-w` / `--wait` for `git commit` / `$EDITOR`.
- **Drag & Drop** — Drop one or more files on the window to open them as tabs (files already open are switched to). Works on X11 and macOS; not available on native Wayland, where `winit` 0.30 does not deliver file drops.
- **Hot Exit & Tab Pinning** — Automatically restores open tabs, cursor/scroll positions, and unsaved scratch buffers across restarts; prompts (*Save / Don't Save / Cancel*) when closing dirty tabs; supports pinned tabs and a right-click tab context menu.
- **Zero-Dependency Native Syntax Highlighting & Themes** — Plain text by default with an opt-in, single-pass `O(N)` Rust syntax scanner (`< 1 ms` & `~0.2 MB` overhead when enabled; no heavy grammar blobs or regex backtracking). Tailored for config & data formats (`INI / Config` / Git Config / `*.sample`, `JSON` / `JSONC`, `YAML`, `TOML`, `Shell / Env`, `Markdown`, `XML / HTML`) plus common languages, across 5 built-in themes (*Dark Mariana*, *Dark Monokai*, *Dark Solarized*, *Light Clean*, *Light Solarized*).

---

## Benchmarks vs. Sublime Text 4

For differences in scope, architecture, and features, see [subnotepad vs. Sublime Text](COMPARISON.md).

Measured head-to-head on Linux (`X11`, isolated clean config for both editors, no third-party plugins, release build `subnotepad -n` vs. `sublime_text --multiinstance --safe-mode` Build 4215).

* **Ready Time**: process spawn → display connection, file decoded into buffer, first frame rendered, and CPU settled to 0% idle (`best` / `avg` across cold runs).
* **PSS (Proportional Set Size)**: Linux `smaps_rollup` summed across the entire process tree (the most accurate Linux memory metric, fairly dividing shared system libraries).

### Footprint & Process Model

| Metric | subnotepad (Rust) | Sublime Text 4 (Build 4215) | Comparison |
|---|---|---|---|
| **Binary / Install Size** | **11.1 MB** (single binary) | **67.6 MB** (`/opt/sublime_text`) | **6.1× smaller** |
| **Processes Spawned** | **1 process** | **4–7 processes** (editor + Python `plugin_host` 3.3/3.8 + helpers) | **up to 7× fewer** |
| **Threads at Idle** | **19 threads** | **27–35 threads** | **~1.7× fewer** |

### Startup / File Open Speed & Memory Usage

| Scenario | Editor | Ready Time (best / avg) | PSS (Real RAM) | RSS | Private Heap |
|---|---|---|---|---|---|
| **Empty Window** | **subnotepad** | **36.3 ms** / 36.7 ms | **31.8 MB** | 41.8 MB | 29.2 MB |
| | Sublime Text 4215 | 255.0 ms / 259.9 ms | 72.6 MB | 120.9 MB | 66.6 MB |
| **10 KB Code** *(250 lines)* | **subnotepad** | **48.3 ms** / 50.9 ms | **31.8 MB** | 41.8 MB | 29.3 MB |
| | Sublime Text 4215 | 745.5 ms / 779.9 ms | 94.5 MB | 155.2 MB | 83.7 MB |
| **10 KB YAML Config** *(Syntax ON)* | **subnotepad** | **49.0 ms** / 49.4 ms | **32.0 MB** | 42.0 MB | 29.5 MB |
| | Sublime Text 4215 | 738.0 ms / 764.7 ms | 98.8 MB | 163.3 MB | 88.2 MB |
| **5 MB Log** *(44k lines)* | **subnotepad** | **57.6 ms** / 58.1 ms | **37.3 MB** | 47.3 MB | 34.8 MB |
| | Sublime Text 4215 | 766.0 ms / 780.2 ms | 104.2 MB | 167.8 MB | 93.5 MB |
| **50 MB Log** *(440k lines)* | **subnotepad** | **113.0 ms** / 119.2 ms | **88.7 MB** | 98.7 MB | 86.2 MB |
| | Sublime Text 4215 | 985.5 ms / 999.4 ms | 175.1 MB | 245.7 MB | 162.4 MB |
| **5 MB Minified JSON** *(1 line)* | **subnotepad** | **60.7 ms** / 63.2 ms | **37.5 MB** | 47.5 MB | 34.9 MB |
| | Sublime Text 4215 | 769.5 ms / 778.0 ms | 110.5 MB | 177.0 MB | 96.6 MB |

> **Summary:** subnotepad reaches 0% idle **7× to 15× faster** while using **2.0× to 3.1× less RAM** (PSS) — and enabling the built-in zero-dependency syntax highlighter adds **< 1 ms** and **~0.2 MB** of memory. *(Note: Sublime Text boots its embedded Python plugin hosts, package archives, and indexing subsystem when opening files even in `--safe-mode`, whereas subnotepad intentionally omits plugin runtimes and uses a single-pass native Rust syntax scanner.)*

---

## Building & Installation

### Prerequisites

**Linux**
- Rust toolchain (`rustc` / `cargo`) 1.92 or newer
- Standard system libraries: `fontconfig`, `freetype`, and `xkbcommon` / `wayland` / `X11`

**macOS**
- Rust toolchain (`rustc` / `cargo`) 1.92 or newer — no extra system libraries needed
- Xcode Command Line Tools (already installed with the Rust toolchain on most Macs) and Xcode's `iconutil` for building the `.app` bundle

### Build & Run
```bash
# Build optimized release binary (target/release/subnotepad)
make release

# Run release binary
make run-release ARGS="README.md:1"

# Run full unit, integration, IPC, and headless render test suite
make test
```

### Install Locally

**Linux** (`~/.local/bin` + `.desktop` launcher):
```bash
make install
```
*(Override `PREFIX=/usr/local` for a system-wide install, or run `make uninstall` to remove.)*

**macOS** (`~/Applications/subnotepad.app` + `~/.local/bin/subnotepad` CLI symlink):
```bash
make install-macos
```
*(Override `APPDIR=/Applications` to install for all users on the machine. `make bundle-macos` only builds `dist/subnotepad.app`; `make uninstall-macos` removes the app and CLI symlink.)*

---

## CLI Usage

```bash
# Open files (reuses running subnotepad window by default; supports :line and :line:col)
subnotepad notes.txt config.json:42:5

# Open in a separate standalone window
subnotepad -n scratch.txt

# Pipe command output directly into an untitled scratch tab
git diff | subnotepad -
journalctl -n 500 | subnotepad -

# Wait until the tab is closed before returning (ideal for $EDITOR / git commit)
export EDITOR="subnotepad -w"
git commit
```

---

## Default Keyboard Shortcuts

All shortcuts can be customized in `keymap.json` in the config directory (accessible via **Preferences → Key Bindings (User JSON)**). On macOS, `Cmd` takes the place of `Ctrl` in every shortcut below (keymap entries can use either `ctrl+` or `cmd+`), and the editor follows the standard macOS text bindings: `Cmd+←/→` to line start/end, `Cmd+↑/↓` to document start/end, `Cmd+Backspace` / `Cmd+Delete` to delete to line start/end, `Option+←/→` by word, `Option+Backspace` / `Option+Delete` to delete a word, and `Option+Shift+Arrows` to extend by word instead of column selection (`Option+Drag` still selects a column). `Option`+letter types characters as in other Mac apps (`ą`, `@`, `Ω`, ...), so word wrap is `Cmd+Option+Z` there; recent-tab switching stays on `Ctrl+Tab`, because `Cmd+Tab` belongs to the system app switcher. Menus and the command palette show macOS names (`Cmd`, `Option`, `Return`). Files can be opened from Finder (double-click, **Open With**) or by dropping them on the Dock icon; they open as tabs in the running window.

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+P` | Command Palette (fuzzy search all commands, encodings, syntaxes, themes) |
| `Ctrl+T` / `Ctrl+N` | New Tab |
| `Ctrl+O` | Open File... |
| `Ctrl+S` / `Ctrl+Shift+S` | Save / Save As... |
| `F5` | Reload from Disk |
| `Ctrl+W` | Close Tab (prompts if unsaved changes; protects pinned tabs) |
| `Ctrl+Shift+T` | Reopen Closed Tab |
| `Ctrl+Tab` | Switch to Most Recently Used Tab |
| `Ctrl+PgUp` / `Ctrl+PgDn` / `Ctrl+1..9` | Navigate Tabs |
| `Ctrl+F` / `Ctrl+H` | Find / Replace (`Shift+Enter` for newline, `Alt+Enter` Find All → Multi-Cursor) |
| `Alt+R` / `Alt+C` / `Alt+W` (macOS: with `Cmd`) | In the Find bar: toggle Regex / Case Sensitive / Whole Word |
| `F3` / `Shift+F3` | Find Next / Find Previous |
| `Ctrl+Shift+H` / `Ctrl+Alt+Enter` | Replace Next / Replace All |
| `Ctrl+G` | Go to `line[:col]` |
| `Ctrl+D` / `Ctrl+K, Ctrl+D` | Quick Add Next / Skip Next Occurrence |
| `Alt+F3` | Select All Occurrences |
| `Ctrl+Click` | Add / Remove Cursor |
| `Alt+Drag` / `Alt+Shift+Arrows` | Rectangular / Column Selection |
| `Ctrl+Shift+D` / `Ctrl+Shift+K` | Duplicate Line / Delete Line |
| `Ctrl+Shift+Up` / `Ctrl+Shift+Down` | Move Line(s) Up / Down |
| `Ctrl+]` / `Ctrl+[` | Indent / Unindent Lines |
| `Ins` (macOS: `Cmd+Option+O`) | Toggle Overwrite / Insert Mode (`INS` / `OVR`, or click the status bar pill) |
| `Alt+Z` (macOS: `Cmd+Option+Z`) | Toggle Word Wrap |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` / `Ctrl+Wheel` | Zoom In / Out / Reset |
| `F10` | Open the menu bar (arrows move, `Enter` chooses, `Esc` closes) |
| `Shift+F10` / `Menu` | Open the active tab's context menu |
| `Esc` | Dismiss open popup / Find bar / multi-cursors, or Quit editor |

---

## Configuration (`settings.json`)

Configuration lives in `settings.json` in the config directory (`~/.config/subnotepad/settings.json` on Linux, `~/Library/Application Support/subnotepad/settings.json` on macOS; openable via **Preferences → Settings (User JSON)** alongside **Settings (Default Reference)**). Changes apply immediately on save:

```jsonc
{
    "font_family": "monospace",
    "font_size": 14.0,
    "line_height": 1.4,
    "theme": "Dark (Mariana)",
    "syntax_highlighting": false,
    "tab_size": 4,
    "insert_spaces": true,
    "detect_indentation": true,
    "auto_indent": true,
    "word_wrap": false,
    "show_line_numbers": true,
    "show_whitespace": false,
    "highlight_current_line": true,
    "highlight_matching_brackets": true,
    "smart_highlighting": true,
    "scroll_past_end": true,
    "trim_trailing_white_space_on_save": false,
    "default_encoding": "UTF-8",
    "fallback_encoding": "Windows-1252",
    "default_line_ending": "LF",
    "large_file_threshold_mb": 20,
    "hot_exit": true,
    "recent_files_limit": 25
}
```

---

## Architecture

The workspace is split into two crates for speed, testability, and zero UI lock-in:

- **`crates/editor-core`** — Pure Rust core (zero GUI dependencies): `ropey` text buffer, multi-cursor & rectangular selection engine, transactional undo/redo history, 42-codec encoding & EOL engine (`encoding_rs` + `chardetng`), literal & regex search/replace with Preserve Case, zero-dependency single-pass syntax highlighter, JSONC settings/keymap loader, and Hot Exit session manager.
- **`crates/editor-app`** — Native GUI & OS shell: `winit` windowing, `softbuffer` ARGB pixel canvas, `cosmic-text` HarfBuzz font shaping & rasterization, Unix domain socket single-instance IPC, `notify` live config watcher, `rfd` native file dialogs, and `arboard` clipboard integration.

## License

[MIT](LICENSE)
