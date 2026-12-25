# Installs for the current user by default. For everyone:
#   make build && sudo make install PREFIX=/usr/local
CARGO  ?= cargo
PREFIX ?= $(HOME)/.local
BIN    := target/release/subnotepad
FILE   ?=
ARGS   ?=
BINDIR  := $(DESTDIR)$(PREFIX)/bin
APPDIR  := $(DESTDIR)$(PREFIX)/share/applications
HICOLOR := $(DESTDIR)$(PREFIX)/share/icons/hicolor
ICON_SIZES := 16 24 32 48 64 128 256 512
ICON_SVG := assets/icons/hicolor/scalable/apps/subnotepad.svg

# Under sudo, HOME is root's: the default PREFIX would install into /root/.local.
define not_root_home
	@if [ "$$(id -u)" = 0 ] && [ "$(origin PREFIX)" = file ]; then \
		echo "as root, give PREFIX: sudo make $@ PREFIX=/usr/local (or run make $@ without sudo)"; exit 1; fi
endef

# Builds first, but never as root: that would leave root-owned files in target/.
define build_unless_root
	@if [ "$$(id -u)" != 0 ]; then $(MAKE) --no-print-directory build; \
	elif [ ! -x $(BIN) ]; then echo "$(BIN) not found: run 'make build' first, without sudo"; exit 1; fi
endef

# Tells the desktop about the change. Skipped for staged installs. An icon cache
# is only updated if there is one: a new one would hide icons added later.
define refresh
	@if [ -z "$(DESTDIR)" ]; then \
		update-desktop-database -q "$(APPDIR)" 2>/dev/null; \
		if [ -f "$(HICOLOR)/icon-theme.cache" ]; then gtk-update-icon-cache -qtf "$(HICOLOR)"; fi; \
		touch "$(HICOLOR)" 2>/dev/null; \
	fi; true
endef

.DEFAULT_GOAL := help
.PHONY: help build release debug run run-debug test lint fmt check install uninstall icons clean

help: ## Show this list
	@awk -F ':.*## ' '/^[a-z-]+:.*## / {printf "  make %-15s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

build: ## Build the optimised app (target/release/subnotepad)
	$(CARGO) build --release --locked

release: build

debug: ## Build a debug version
	$(CARGO) build

run: ## Build and start (make run FILE=notes.txt, or ARGS="README.md:1")
	$(CARGO) run --release -- $(if $(FILE),"$(FILE)") $(ARGS)

run-debug: ## Build and start a debug version
	$(CARGO) run -- $(if $(FILE),"$(FILE)") $(ARGS)

test: ## Run all tests
	$(CARGO) test --locked

lint: ## Check formatting and common mistakes
	$(CARGO) fmt --all --check
	$(CARGO) clippy --all-targets --locked -- -D warnings

fmt: ## Format the code
	$(CARGO) fmt --all

check: lint test ## What CI runs: do this before a push

install: ## Build and install the app, menu entry and icons
	$(not_root_home)
	$(build_unless_root)
	install -Dm755 $(BIN) "$(BINDIR)/subnotepad"
	install -Dm644 assets/subnotepad.desktop "$(APPDIR)/subnotepad.desktop"
	sed -i 's|^Exec=subnotepad|Exec=$(PREFIX)/bin/subnotepad|' "$(APPDIR)/subnotepad.desktop"
	for s in $(ICON_SIZES); do \
		install -Dm644 "assets/icons/hicolor/$${s}x$${s}/apps/subnotepad.png" "$(HICOLOR)/$${s}x$${s}/apps/subnotepad.png" || exit 1; \
	done
	install -Dm644 $(ICON_SVG) "$(HICOLOR)/scalable/apps/subnotepad.svg"
	$(refresh)

uninstall: ## Remove what install added
	$(not_root_home)
	rm -f "$(BINDIR)/subnotepad" "$(APPDIR)/subnotepad.desktop" \
		"$(HICOLOR)"/*/apps/subnotepad.png "$(HICOLOR)/scalable/apps/subnotepad.svg"
	$(refresh)

icons: ## Make the PNG icons again from the SVG (needs rsvg-convert, magick)
	for s in $(ICON_SIZES); do \
		install -d assets/icons/hicolor/$${s}x$${s}/apps; \
		rsvg-convert -w $$s -h $$s $(ICON_SVG) -o assets/icons/hicolor/$${s}x$${s}/apps/subnotepad.png; \
	done
	magick assets/icons/hicolor/64x64/apps/subnotepad.png -depth 8 rgba:crates/editor-app/src/icon-64.rgba

clean: ## Delete build files (target/)
	$(CARGO) clean
