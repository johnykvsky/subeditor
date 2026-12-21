CARGO ?= cargo
BIN := subnotepad
PREFIX ?= $(HOME)/.local
BINDIR := $(PREFIX)/bin
DESKTOPDIR ?= $(HOME)/.local/share/applications
ICONDIR ?= $(HOME)/.local/share/icons/hicolor
ICON_SIZES := 16 24 32 48 64 128 256 512
ICON_SVG := assets/icons/hicolor/scalable/apps/subnotepad.svg
ARGS ?=
PLATFORM := $(shell uname -s)
VERSION := $(shell awk -F'"' '/^version = /{print $$2; exit}' Cargo.toml)
APPDIR ?= $(HOME)/Applications
APP_BUNDLE := dist/$(BIN).app
ICONSET := build/macos/$(BIN).iconset
# "-" signs ad hoc (no Apple account, fine for this Mac). Set to a "Developer ID Application: ..."
# identity from your keychain to build a bundle other Macs accept (then run notarize-macos).
SIGN_IDENTITY ?= -
# Keychain profile created once with: xcrun notarytool store-credentials <name> ...
NOTARY_PROFILE ?=

.PHONY: all build release run run-release test check fmt clippy install install-desktop uninstall uninstall-desktop bundle-macos notarize-macos install-macos uninstall-macos icons packages clean help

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
	@echo "  make install          - Install release binary + Linux .desktop entry"
	@echo "  make install-desktop  - Install Linux .desktop launcher + icons"
	@echo "  make bundle-macos     - Build dist/$(BIN).app (macOS app bundle)"
	@echo "  make notarize-macos   - Notarize + staple dist/$(BIN).app (needs SIGN_IDENTITY, NOTARY_PROFILE)"
	@echo "  make install-macos    - Install $(BIN).app into ~/Applications + CLI symlink"
	@echo "  make icons            - Regenerate PNG icons from the SVG (needs rsvg-convert, magick)"
	@echo "  make uninstall        - Remove installed binary and .desktop entry"
	@echo "  make uninstall-desktop - Remove Linux .desktop launcher + icons"
	@echo "  make uninstall-macos  - Remove ~/Applications/$(BIN).app + CLI symlink"
	@echo "  make packages         - List newer versions of dependencies (changes nothing)"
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

ifeq ($(PLATFORM),Darwin)
install: install-macos
else
install: release install-desktop
	install -d "$(BINDIR)"
	install -m 755 "target/release/$(BIN)" "$(BINDIR)/$(BIN)"
	@echo "Installed $(BINDIR)/$(BIN)"
endif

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

ifeq ($(PLATFORM),Darwin)
uninstall: uninstall-macos
else
uninstall: uninstall-desktop
	rm -f "$(BINDIR)/$(BIN)"
	@echo "Removed $(BINDIR)/$(BIN)"
endif

uninstall-desktop:
	rm -f "$(DESKTOPDIR)/subnotepad.desktop"
	rm -f "$(ICONDIR)"/*/apps/subnotepad.png "$(ICONDIR)/scalable/apps/subnotepad.svg"
	-update-desktop-database "$(DESKTOPDIR)" 2>/dev/null || true
	@echo "Removed $(DESKTOPDIR)/subnotepad.desktop"

# --- macOS app bundle -------------------------------------------------------
# Packs the release binary into dist/subnotepad.app with an .icns built from the
# existing hicolor PNGs plus assets/macos/icon_1024.png. Only runs on macOS (needs iconutil).
ifneq ($(PLATFORM),Darwin)
bundle-macos:
	@echo "bundle-macos requires macOS"; exit 1
else
bundle-macos: release
	rm -rf "$(APP_BUNDLE)" "$(ICONSET)"
	install -d "$(APP_BUNDLE)/Contents/MacOS" "$(APP_BUNDLE)/Contents/Resources" "$(ICONSET)"
	install -m 755 "target/release/$(BIN)" "$(APP_BUNDLE)/Contents/MacOS/$(BIN)"
	sed 's/@VERSION@/$(VERSION)/g' assets/macos/Info.plist > "$(APP_BUNDLE)/Contents/Info.plist"
	cp assets/icons/hicolor/16x16/apps/subnotepad.png "$(ICONSET)/icon_16x16.png"
	cp assets/icons/hicolor/32x32/apps/subnotepad.png "$(ICONSET)/icon_16x16@2x.png"
	cp assets/icons/hicolor/32x32/apps/subnotepad.png "$(ICONSET)/icon_32x32.png"
	cp assets/icons/hicolor/64x64/apps/subnotepad.png "$(ICONSET)/icon_32x32@2x.png"
	cp assets/icons/hicolor/128x128/apps/subnotepad.png "$(ICONSET)/icon_128x128.png"
	cp assets/icons/hicolor/256x256/apps/subnotepad.png "$(ICONSET)/icon_128x128@2x.png"
	cp assets/icons/hicolor/256x256/apps/subnotepad.png "$(ICONSET)/icon_256x256.png"
	cp assets/icons/hicolor/512x512/apps/subnotepad.png "$(ICONSET)/icon_256x256@2x.png"
	cp assets/icons/hicolor/512x512/apps/subnotepad.png "$(ICONSET)/icon_512x512.png"
	cp assets/macos/icon_1024.png "$(ICONSET)/icon_512x512@2x.png"
	iconutil -c icns "$(ICONSET)" -o "$(APP_BUNDLE)/Contents/Resources/subnotepad.icns"
	@# Sign the whole bundle last, so Info.plist and the icon are sealed with the binary
	@if [ "$(SIGN_IDENTITY)" = "-" ]; then \
		codesign --force --sign - "$(APP_BUNDLE)"; \
	else \
		codesign --force --sign "$(SIGN_IDENTITY)" --options runtime --timestamp "$(APP_BUNDLE)"; \
	fi
	codesign --verify --strict --verbose=1 "$(APP_BUNDLE)"
	@echo "Built $(APP_BUNDLE) (signed: $(SIGN_IDENTITY))"
endif

# Apple checks the Developer ID-signed bundle and returns a ticket; stapling it lets Gatekeeper
# open the app on other Macs without warnings, even offline.
notarize-macos: bundle-macos
	@test "$(SIGN_IDENTITY)" != "-" || { echo "notarize-macos needs SIGN_IDENTITY=\"Developer ID Application: ...\""; exit 1; }
	@test -n "$(NOTARY_PROFILE)" || { echo "notarize-macos needs NOTARY_PROFILE=<notarytool keychain profile>"; exit 1; }
	ditto -c -k --keepParent "$(APP_BUNDLE)" "build/macos/$(BIN).zip"
	xcrun notarytool submit "build/macos/$(BIN).zip" --keychain-profile "$(NOTARY_PROFILE)" --wait
	xcrun stapler staple "$(APP_BUNDLE)"
	spctl --assess --type execute --verbose "$(APP_BUNDLE)"

install-macos: bundle-macos
	install -d "$(APPDIR)" "$(BINDIR)"
	rm -rf "$(APPDIR)/$(BIN).app"
	cp -R "$(APP_BUNDLE)" "$(APPDIR)/$(BIN).app"
	ln -sf "$(APPDIR)/$(BIN).app/Contents/MacOS/$(BIN)" "$(BINDIR)/$(BIN)"
	@echo "Installed $(APPDIR)/$(BIN).app and linked $(BINDIR)/$(BIN)"

uninstall-macos:
	rm -rf "$(APPDIR)/$(BIN).app"
	rm -f "$(BINDIR)/$(BIN)"
	@echo "Removed $(APPDIR)/$(BIN).app and $(BINDIR)/$(BIN)"

icons:
	for s in $(ICON_SIZES); do \
		install -d assets/icons/hicolor/$${s}x$${s}/apps; \
		rsvg-convert -w $$s -h $$s $(ICON_SVG) -o assets/icons/hicolor/$${s}x$${s}/apps/subnotepad.png; \
	done
	magick assets/icons/hicolor/64x64/apps/subnotepad.png -depth 8 rgba:crates/editor-app/src/icon-64.rgba
	@# macOS Retina 512@2x icon; kept out of hicolor so Linux installs stay unchanged
	rsvg-convert -w 1024 -h 1024 $(ICON_SVG) -o assets/macos/icon_1024.png

# Read-only: reports newer crate versions, leaves Cargo.toml and Cargo.lock untouched.
packages:
	CARGO="$(CARGO)" sh scripts/packages.sh .

clean:
	$(CARGO) clean
	rm -rf dist build
