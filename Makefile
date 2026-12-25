CARGO ?= cargo
BIN := subnotepad
PREFIX ?= $(HOME)/.local
BINDIR := $(PREFIX)/bin
DESKTOPDIR ?= $(HOME)/.local/share/applications
ICONDIR ?= $(HOME)/.local/share/icons/hicolor
ICON_SIZES := 16 24 32 48 64 128 256 512
ICON_SVG := assets/icons/hicolor/scalable/apps/subnotepad.svg
ARGS ?=

.PHONY: all build release run run-release test check fmt clippy lint install install-desktop uninstall uninstall-desktop icons clean help

all: build

help:
	@echo "subnotepad Makefile targets:"
	@echo "  make build            - Build debug binary (default)"
	@echo "  make release          - Build optimized release binary"
	@echo "  make run              - Run debug binary (use ARGS='file.txt')"
	@echo "  make run-release      - Run release binary (use ARGS='file.txt')"
	@echo "  make test             - Run all unit, integration, and render tests"
	@echo "  make check            - Fast compilation check without linking"
	@echo "  make fmt              - Format code with rustfmt"
	@echo "  make clippy           - Run Clippy linter"
	@echo "  make lint             - Check formatting and lints, like CI"
	@echo "  make install          - Install release binary + Linux .desktop entry"
	@echo "  make install-desktop  - Install Linux .desktop launcher + icons"
	@echo "  make icons            - Regenerate PNG icons from the SVG (needs rsvg-convert, magick)"
	@echo "  make uninstall        - Remove installed binary and .desktop entry"
	@echo "  make uninstall-desktop - Remove Linux .desktop launcher + icons"
	@echo "  make clean            - Remove build artifacts (cargo clean)"

build:
	$(CARGO) build

release:
	$(CARGO) build --release

run:
	$(CARGO) run -- $(ARGS)

run-release:
	$(CARGO) run --release -- $(ARGS)

test:
	$(CARGO) test

check:
	$(CARGO) check --all-targets

fmt:
	$(CARGO) fmt --all

clippy:
	$(CARGO) clippy --all-targets -- -D warnings

lint:
	$(CARGO) fmt --all --check
	$(CARGO) clippy --all-targets --locked -- -D warnings

install: release install-desktop
	install -d "$(BINDIR)"
	install -m 755 "target/release/$(BIN)" "$(BINDIR)/$(BIN)"
	@echo "Installed $(BINDIR)/$(BIN)"

install-desktop:
	install -d "$(DESKTOPDIR)"
	sed "s|^Exec=subnotepad %F|Exec=$(BINDIR)/$(BIN) %F|" assets/subnotepad.desktop > "$(DESKTOPDIR)/subnotepad.desktop"
	chmod 644 "$(DESKTOPDIR)/subnotepad.desktop"
	for d in assets/icons/hicolor/*/apps; do \
		size=$$(basename $$(dirname $$d)); \
		install -d "$(ICONDIR)/$$size/apps"; \
		install -m 644 $$d/subnotepad.* "$(ICONDIR)/$$size/apps/"; \
	done
	-gtk-update-icon-cache -q -t "$(ICONDIR)" 2>/dev/null || true
	-update-desktop-database "$(DESKTOPDIR)" 2>/dev/null || true
	@echo "Installed $(DESKTOPDIR)/subnotepad.desktop"

uninstall: uninstall-desktop
	rm -f "$(BINDIR)/$(BIN)"
	@echo "Removed $(BINDIR)/$(BIN)"

uninstall-desktop:
	rm -f "$(DESKTOPDIR)/subnotepad.desktop"
	rm -f "$(ICONDIR)"/*/apps/subnotepad.png "$(ICONDIR)/scalable/apps/subnotepad.svg"
	-update-desktop-database "$(DESKTOPDIR)" 2>/dev/null || true
	@echo "Removed $(DESKTOPDIR)/subnotepad.desktop"

icons:
	for s in $(ICON_SIZES); do \
		install -d assets/icons/hicolor/$${s}x$${s}/apps; \
		rsvg-convert -w $$s -h $$s $(ICON_SVG) -o assets/icons/hicolor/$${s}x$${s}/apps/subnotepad.png; \
	done
	magick assets/icons/hicolor/64x64/apps/subnotepad.png -depth 8 rgba:crates/editor-app/src/icon-64.rgba

clean:
	$(CARGO) clean
