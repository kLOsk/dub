.DEFAULT_GOAL := help

# Pin the Apple build output to a predictable location inside the repo
# (apple/build/, which is gitignored) instead of Xcode's default
# DerivedData cave under ~/Library. Re-export so recipes see the value.
APP_BUILD_DIR ?= $(CURDIR)/apple/build
APP_CONFIG    ?= Debug
APP_BUNDLE     = $(APP_BUILD_DIR)/Build/Products/$(APP_CONFIG)/Dub.app

# Signing for `make app` and the Swift test host. Ad hoc, every rebuild is
# a new app to macOS, which asks for the microphone again (rig,
# 2026-11-28). With an Apple Development certificate in the keychain and
# DUB_TEAM_ID in .env (or the environment), the signature names the team
# and survives a rebuild, and so does the microphone grant. Without
# either it stays ad hoc and says why. A release is re-signed with the
# Developer ID in `dist` either way.
DUB_TEAM_ID  ?= $(shell sed -n 's/^DUB_TEAM_ID=//p' .env 2>/dev/null | tr -d '[:space:]' | head -1)
DEV_IDENTITY ?= Apple Development
HAVE_DEV_IDENTITY := $(shell security find-identity -v -p codesigning 2>/dev/null | grep -q '"$(DEV_IDENTITY)' && echo yes)
ifneq ($(and $(DUB_TEAM_ID),$(HAVE_DEV_IDENTITY)),)
APP_SIGNING      = CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="$(DEV_IDENTITY)" DEVELOPMENT_TEAM=$(DUB_TEAM_ID)
APP_SIGNING_NOTE = Signed: $(DEV_IDENTITY), team from DUB_TEAM_ID. macOS keeps the microphone grant across rebuilds.
else ifeq ($(HAVE_DEV_IDENTITY),yes)
APP_SIGNING      =
APP_SIGNING_NOTE = Signed ad hoc: an $(DEV_IDENTITY) certificate is in the keychain but DUB_TEAM_ID is not in .env.
else
APP_SIGNING      =
APP_SIGNING_NOTE = Signed ad hoc: no $(DEV_IDENTITY) certificate in the keychain, so macOS asks for the microphone again after every rebuild.
endif

.PHONY: help fmt fmt-check clippy test smoke rig rig-short rig-walk rig-drive rt-audit cov fuzz-quick soak clean ci hooks docs-check deny audit attribution app app-release dist run-app open-app xcframework snapshot sweep check-stale

# --- Build-artifact hygiene -------------------------------------------
#
# Stale artifacts in target/debug/deps cost far more than disk. Process
# exec from a directory that large gets dramatically slower, and nextest
# runs one process per *test* — so the penalty is paid 1400 times a run.
# Measured on this tree at 177,922 accumulated files: 562 ms per exec
# against 7 ms from a normal directory, i.e. ~780 s of the 789 s
# workspace suite. Cleaning took it to 26 s. The cost scales with
# sibling count (1k -> 7 ms, 5k -> 15 ms, 20k -> 41 ms), which is where
# STALE_MAX is set.
#
# `sweep` removes only what cargo has not touched for STALE_DAYS, so the
# current build survives and nothing is rebuilt. Deliberately *not*
# `cargo clean` on every build — that would force a full rebuild every
# time, which is the opposite of the point.
STALE_MAX  ?= 20000
STALE_DAYS ?= 14

help:
	@echo "Dub — common targets"
	@echo "  make test          run all tests (cargo nextest + clippy)"
	@echo "  make smoke         run the dub-cli smoke binary"
	@echo "  make rt-audit      run the RT-safety harness"
	@echo "  make rig           the rig checklist read aloud, one item at a time (RIG='--section 2')"
	@echo "  make rig-short     only what 1.0 still waits for, in the order of an evening"
	@echo "  make rig-walk      the timecode items with no key to press"
	@echo "  make rig-drive     the click / drag / window helpers the agent's rig runs use"
	@echo "  make fmt           cargo fmt"
	@echo "  make fmt-check     cargo fmt --check"
	@echo "  make clippy        cargo clippy --all-targets -- -D warnings"
	@echo "  make cov           coverage report (requires cargo-llvm-cov)"
	@echo "  make fuzz-quick    run fuzz targets for 60s each (needs cargo-fuzz + nightly)"
	@echo "  make soak          1-hour offline render soak (placeholder)"
	@echo "  make ci            run the full CI pipeline locally"
	@echo "  make docs-check    fail if the docs drift from the code"
	@echo "  make deny          fail if a dependency licence is not allowed (deny.toml)"
	@echo "  make audit         RUSTSEC advisories (needs network; not in ci)"
	@echo "  make attribution   regenerate the bundled open-source licence file"
	@echo "  make hooks         install the pre-push CI gate (once per clone)"
	@echo "  make clean         cargo clean (removes everything; forces a full rebuild)"
	@echo "  make sweep         drop build artifacts unused for $(STALE_DAYS) days"
	@echo ""
	@echo "Apple shell"
	@echo "  make app           build Dub.app (Debug) -> apple/build/Build/Products/Debug/Dub.app"
	@echo "  make app-release   build Dub.app (Release)"
	@echo "  make dist          universal Release build zipped for a GitHub release (dist/)"
	@echo "  make run-app       build + launch Dub.app"
	@echo "  make open-app      open the apple/build/Build/Products/$(APP_CONFIG)/ folder in Finder"

fmt:
	cargo fmt

fmt-check:
	cargo fmt --check

clippy:
	cargo clippy --all-targets --workspace -- -D warnings

# Prefer nextest if installed; fall back to cargo test.
test: check-stale clippy
	@if command -v cargo-nextest >/dev/null 2>&1; then \
		cargo nextest run --workspace; \
	else \
		echo "[hint] install cargo-nextest for faster runs: cargo install cargo-nextest --locked"; \
		cargo test --workspace; \
	fi

smoke:
	cargo run -p dub-cli -- smoke

# The DJ's half of docs/RIG-CHECKLIST.md, spoken, each item recorded from
# the interface into testdata/rig-takes/. RIG passes flags through:
# make rig RIG='--section 2', RIG=--list, RIG=--mute.
rig:
	cargo run -q -p dub-cli -- rig-coach --record $(RIG)

# The numbered items of it only, by their numbers.
rig-short:
	cargo run -q -p dub-cli -- rig-coach --record --short $(RIG)

# The timecode items of that list with no key to press: a voice says what to
# do, the records say when it is done, and hold / pull back answers yes / no.
# make rig-walk WALK='--from 9', WALK=--list; WALK=--open is what the first walk left.
rig-walk:
	cargo run -q -p dub-cli -- rig-walk $(WALK)

# The agent's half: synthetic clicks and window ids for driving Dub during
# the checklist's robot and loop items (scripts/rig/lib.sh uses them).
RIG_DRIVE_TOOLS = click tap2 taps rclick drag type winlist
rig-drive: $(addprefix target/rig-drive/,$(RIG_DRIVE_TOOLS))

target/rig-drive/%: tools/rig-drive/%.swift
	@mkdir -p target/rig-drive
	swiftc -O $< -o $@

rt-audit:
	cargo run -p dub-cli -- rt-audit

cov:
	@command -v cargo-llvm-cov >/dev/null 2>&1 || { \
		echo "cargo-llvm-cov not installed. Install: cargo install cargo-llvm-cov --locked"; exit 1; }
	cargo llvm-cov --workspace --html --output-dir coverage

fuzz-quick:
	@if ! command -v cargo-fuzz >/dev/null 2>&1; then \
		echo "cargo-fuzz not installed — skipping. Install: cargo install cargo-fuzz (needs a nightly toolchain)."; \
	elif ! rustup toolchain list 2>/dev/null | grep -q nightly; then \
		echo "nightly toolchain not installed — skipping. Install: rustup toolchain install nightly."; \
	else \
		cd fuzz && for t in $$(cargo +nightly fuzz list); do \
			echo "==> fuzzing $$t for 60s"; \
			cargo +nightly fuzz run $$t -- -max_total_time=60 || exit 1; \
		done; \
	fi

soak:
	@echo "[placeholder] soak harness lands in M2. See PRD §2.2.0 phase B."

docs-check:
	./scripts/check-docs.sh

# Licence / dependency policy — see deny.toml. Offline and fast, so it
# belongs in the push gate: Dub is MIT OR Apache-2.0 and a copyleft
# dependency taken by accident would drag every distributed binary with
# it.
deny:
	@if command -v cargo-deny >/dev/null 2>&1; then \
		cargo deny check licenses bans sources; \
	else \
		echo "cargo-deny not installed - skipping (cargo install cargo-deny --locked)"; \
	fi

# RUSTSEC advisories. Deliberately NOT in `ci`: it needs the network,
# and an advisory published upstream would turn an unrelated push red.
# Run it when you want to know, not on every commit.
audit:
	cargo deny check advisories

# The attribution bundle that ships inside the app. Regenerate whenever
# the dependency graph changes; the file is tracked so a release build
# never depends on cargo-about being installed.
attribution:
	cargo about generate about.hbs -o apple/Dub/Resources/Acknowledgments.html
	@echo "wrote apple/Dub/Resources/Acknowledgments.html"

ci: docs-check deny fmt-check clippy test
	@echo "Local CI pipeline complete."

# Point git at the tracked hook directory. Idempotent; run once per
# clone (scripts/bootstrap.sh does it for you).
hooks:
	@git config core.hooksPath .githooks
	@echo "git hooks -> .githooks (pre-push runs fmt + clippy + docs-check + tests + snapshots)"

clean:
	cargo clean
	rm -rf $(APP_BUILD_DIR)

# ----- Apple shell -----------------------------------------------------
#
# All `app*` targets pin Xcode's DerivedData to $(APP_BUILD_DIR) so the
# built .app lives at a stable, repo-relative path (apple/build/Build/...).
# The first invocation also runs ./scripts/bootstrap.sh to ensure the
# Rust xcframework + UniFFI bindings + xcodegen project are present.
#
# Override the build config via APP_CONFIG=Release (or use `make
# app-release`); override the directory via APP_BUILD_DIR=/some/path.

# Internal: regenerate xcodeproj + xcframework. Re-runs are safe / fast
# (skipped work is a no-op).
$(CURDIR)/apple/Dub.xcodeproj/project.pbxproj: apple/project.yml
	./scripts/bootstrap.sh

# The Swift target links against this universal static lib. If any
# Rust FFI source is newer than it, the Apple build will silently
# pick up stale Rust behaviour (this exact trap shipped a "library
# looks empty" bug in M11d once already). Guard with shell `find`
# so an up-to-date tree pays only a few millisecond stat walk and
# skips the (slow) cargo + lipo + uniffi-bindgen pipeline.
XCFRAMEWORK_LIB := $(CURDIR)/apple/DubCore.xcframework/macos-arm64_x86_64/libdub_ffi.a

xcframework:
	@if [ ! -f "$(XCFRAMEWORK_LIB)" ] \
	    || [ -n "$$(find $(CURDIR)/crates -name '*.rs' -not -path '*/target/*' -newer $(XCFRAMEWORK_LIB) -print -quit 2>/dev/null)" ] \
	    || [ -n "$$(find $(CURDIR)/crates -name 'Cargo.toml' -newer $(XCFRAMEWORK_LIB) -print -quit 2>/dev/null)" ] \
	    || [ $(CURDIR)/Cargo.toml -nt $(XCFRAMEWORK_LIB) ] \
	    || [ $(CURDIR)/Cargo.lock -nt $(XCFRAMEWORK_LIB) ]; then \
	    echo "==> Rust FFI sources changed; rebuilding DubCore.xcframework"; \
	    ./scripts/build-xcframework.sh; \
	else \
	    echo "==> DubCore.xcframework up to date"; \
	fi

app: check-stale xcframework $(CURDIR)/apple/Dub.xcodeproj/project.pbxproj
	@mkdir -p $(APP_BUILD_DIR)
	xcodebuild build \
	    -project apple/Dub.xcodeproj \
	    -scheme Dub \
	    -configuration $(APP_CONFIG) \
	    -destination 'platform=macOS' \
	    -derivedDataPath $(APP_BUILD_DIR) \
	    $(APP_SIGNING) \
	    | xcbeautify 2>/dev/null || \
	xcodebuild build \
	    -project apple/Dub.xcodeproj \
	    -scheme Dub \
	    -configuration $(APP_CONFIG) \
	    -destination 'platform=macOS' \
	    -derivedDataPath $(APP_BUILD_DIR) \
	    $(APP_SIGNING)
	@echo ""
	@echo "Built: $(APP_BUNDLE)"
	@echo "$(APP_SIGNING_NOTE)"

app-release:
	$(MAKE) app APP_CONFIG=Release

# The release artifact: a universal (Apple Silicon + Intel) Release build,
# zipped with `ditto` so the bundle's signature and symlinks survive, plus
# its SHA-256. Named after the workspace version; the tag is `v<version>`.
DUB_VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
DIST_ZIP     = dist/Dub-$(DUB_VERSION)-macOS-universal.zip
# The same zip under a name with no version, uploaded beside it on every
# release, so `releases/latest/download/Dub-macOS-universal.zip` (the
# README's download button) always gets the newest Dub. GitHub resolves
# `latest` only for a release not marked pre-release.
DIST_LATEST  = dist/Dub-macOS-universal.zip
DIST_APP     = $(APP_BUILD_DIR)/Build/Products/Release/Dub.app

# Signing (2026-11-26). A release is signed with the Developer ID in the
# login keychain, under the hardened runtime, then notarized by Apple and
# the ticket stapled to the app, so it opens with a double-click instead of
# "Open Anyway". Nothing secret lives here: the identity is found in the
# keychain by name, and the notary credentials are a keychain profile,
# stored once with
#     xcrun notarytool store-credentials dub-notary --apple-id <id> --team-id <team>
# Xcode still signs ad hoc; the release signature replaces it here, so a
# Release build needs no certificate on a machine that doesn't ship.
# `make dist ADHOC=1` builds the old ad-hoc, un-notarized zip.
SIGN_IDENTITY  ?= Developer ID Application
NOTARY_PROFILE ?= dub-notary

dist:
	$(MAKE) app APP_CONFIG=Release
	@lipo -info "$(DIST_APP)/Contents/MacOS/Dub" \
	    | grep -q 'x86_64 arm64\|arm64 x86_64' \
	    || { echo "dist: Dub.app is not universal"; exit 1; }
	@mkdir -p dist
	@rm -f "$(DIST_ZIP)" "$(DIST_ZIP).sha256" "$(DIST_LATEST)"
	@# Xcode rebuilds into the bundle it made on the first Release build, so
	@# its folders keep that day's date and Finder shows it on the download.
	@# Folder dates are not part of the code signature.
	find "$(DIST_APP)" -type d -exec touch {} +
ifneq ($(ADHOC),1)
	@security find-identity -v -p codesigning | grep -q "$(SIGN_IDENTITY)" \
	    || { echo "dist: no \"$(SIGN_IDENTITY)\" certificate in the keychain (ADHOC=1 to ship unsigned)"; exit 1; }
	codesign --force --timestamp --options runtime \
	    --entitlements apple/Dub/Dub.entitlements \
	    --sign "$(SIGN_IDENTITY)" "$(DIST_APP)"
	codesign --verify --strict --verbose=2 "$(DIST_APP)"
	@# Apple notarizes a zip of the app; the ticket is then stapled to the
	@# app itself, so it opens offline too, and the shipped zip is made
	@# after, from the stapled app.
	ditto -c -k --keepParent "$(DIST_APP)" dist/notarize.zip
	xcrun notarytool submit dist/notarize.zip --keychain-profile "$(NOTARY_PROFILE)" --wait
	rm -f dist/notarize.zip
	xcrun stapler staple "$(DIST_APP)"
	spctl --assess --type execute --verbose=2 "$(DIST_APP)"
endif
	ditto -c -k --sequesterRsrc --keepParent \
	    "$(DIST_APP)" "$(DIST_ZIP)"
	cd dist && shasum -a 256 "$(notdir $(DIST_ZIP))" > "$(notdir $(DIST_ZIP)).sha256"
	cp "$(DIST_ZIP)" "$(DIST_LATEST)"
	@echo ""
	@echo "Release artifact: $(DIST_ZIP) (+ $(DIST_LATEST) for the README button)"
	@cat "$(DIST_ZIP).sha256"

# SwiftUI snapshot suite (C-31). Renders the app's internal views to
# PNGs under apple/DubTests/__Snapshots__/ — no running app, no Metal.
# On a fresh checkout the first run records baselines and reports them
# as failures; commit the PNGs and re-run (they then pass as a visual
# regression gate). Re-record an intentionally-changed view with
# `record: true` on its assertion.
snapshot: xcframework $(CURDIR)/apple/Dub.xcodeproj/project.pbxproj
	xcodebuild test \
	    -project apple/Dub.xcodeproj -scheme Dub \
	    -destination 'platform=macOS' \
	    -derivedDataPath $(APP_BUILD_DIR) \
	    -only-testing:DubTests $(APP_SIGNING) \
	    | xcbeautify 2>/dev/null || \
	xcodebuild test \
	    -project apple/Dub.xcodeproj -scheme Dub \
	    -destination 'platform=macOS' \
	    -derivedDataPath $(APP_BUILD_DIR) \
	    -only-testing:DubTests $(APP_SIGNING)

trace-grid:
	@# Capture every os_signpost from the waveform renderer into a
	@# plain-text file we can diff frame-to-frame to find the source
	@# of intermittent grid steps.
	@#
	@# IMPORTANT: `log stream` does not stream signpost events on
	@# macOS, so we use the marker-and-dump pattern: record a
	@# timestamp, you reproduce the symptom, press Enter, and we
	@# dump every signpost emitted between the marker and now.
	@#
	@# Usage:
	@#   make trace-grid             # writes /tmp/dub-grid-trace.log
	@#   make trace-grid OUT=foo.log
	@#
	@# Workflow:
	@#   1. In one terminal: make run-app
	@#   2. In another terminal: make trace-grid
	@#   3. When prompted, reproduce the jitter in the running app.
	@#   4. Press Enter in the trace-grid terminal.
	@#   5. The file path is printed; share it for analysis.
	@OUT_FILE="$(or $(OUT),/tmp/dub-grid-trace.log)"; \
	MARK="$$(date '+%Y-%m-%d %H:%M:%S')"; \
	echo "Marker: $$MARK"; \
	echo "Reproduce the grid jitter in Dub now."; \
	printf "Press Enter when you're done reproducing... "; \
	read _; \
	echo "Dumping signposts since $$MARK → $$OUT_FILE"; \
	/usr/bin/log show \
	    --predicate 'subsystem == "com.klos.dub.waveform"' \
	    --info --debug --signpost --style compact \
	    --start "$$MARK" \
	    > "$$OUT_FILE"; \
	LINES=$$(wc -l < "$$OUT_FILE"); \
	echo "Wrote $$LINES lines to $$OUT_FILE"; \
	if [ "$$LINES" -le 2 ]; then \
	    echo "  WARNING: file looks empty. Did the waveform actually draw?"; \
	    echo "  (Render thread only fires when a deck is loaded / visible.)"; \
	fi

trace-grid-last:
	@# Variant for "I forgot to mark the start": dump the last N
	@# minutes of waveform signposts. Useful when you've already
	@# reproduced and just want everything in recent memory.
	@#
	@# Usage:
	@#   make trace-grid-last                # last 5 minutes
	@#   make trace-grid-last LAST=10m       # last 10 minutes
	@#   make trace-grid-last OUT=foo.log
	@OUT_FILE="$(or $(OUT),/tmp/dub-grid-trace.log)"; \
	LAST_WINDOW="$(or $(LAST),5m)"; \
	echo "Dumping last $$LAST_WINDOW of subsystem=com.klos.dub.waveform → $$OUT_FILE"; \
	/usr/bin/log show \
	    --predicate 'subsystem == "com.klos.dub.waveform"' \
	    --info --debug --signpost --style compact \
	    --last "$$LAST_WINDOW" \
	    > "$$OUT_FILE"; \
	LINES=$$(wc -l < "$$OUT_FILE"); \
	echo "Wrote $$LINES lines to $$OUT_FILE"

run-app: app
	@# `open` only focuses an already-running instance — it will NOT
	@# relaunch with the freshly-built binary / metallib. Send a
	@# graceful AppleScript quit to any prior instance, then wait for
	@# it to exit, then launch. `osascript ... quit` is a no-op (exit
	@# code 0) if Dub isn't running, so this is safe on a cold start.
	@osascript -e 'tell application "Dub" to quit' >/dev/null 2>&1 || true
	@for i in 1 2 3 4 5 6 7 8; do \
	    if ! pgrep -x Dub >/dev/null 2>&1; then break; fi; \
	    sleep 0.25; \
	done
	@if pgrep -x Dub >/dev/null 2>&1; then \
	    echo "[run-app] Dub did not quit gracefully; force-killing"; \
	    pkill -x Dub || true; \
	    sleep 0.25; \
	fi
	@# Re-register with Launch Services so Finder/Dock drop stale icons
	@# cached against an older copy (Xcode DerivedData, pre-icon builds).
	@/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f -R "$(APP_BUNDLE)" >/dev/null 2>&1 || true
	@touch "$(APP_BUNDLE)"
	@echo "Launching $(APP_BUNDLE)"
	open "$(APP_BUNDLE)"

open-app:
	@if [ -d "$(APP_BUILD_DIR)/Build/Products/$(APP_CONFIG)" ]; then \
	    open "$(APP_BUILD_DIR)/Build/Products/$(APP_CONFIG)"; \
	else \
	    echo "No build at $(APP_BUILD_DIR)/Build/Products/$(APP_CONFIG)/ yet."; \
	    echo "Run: make app"; \
	    exit 1; \
	fi

# Remove build artifacts cargo has not used for STALE_DAYS. Safe to run
# any time: it never removes the current build, so nothing is rebuilt.
sweep:
	@if command -v cargo-sweep >/dev/null 2>&1; then \
		cargo sweep --time $(STALE_DAYS); \
	else \
		echo "[hint] cargo install cargo-sweep --locked   — then 'make sweep'"; \
		echo "       (or 'cargo clean' to remove everything and rebuild)"; \
	fi

# Cheap guard in front of test / app. Counts, and only acts when the
# directory is big enough for the exec penalty to matter.
check-stale:
	@n=$$(ls target/debug/deps 2>/dev/null | wc -l | tr -d ' '); \
	if [ "$${n:-0}" -gt $(STALE_MAX) ]; then \
		echo "[hygiene] target/debug/deps holds $$n files; every test process pays for that."; \
		echo "[hygiene] sweeping artifacts unused for $(STALE_DAYS) days..."; \
		$(MAKE) --no-print-directory sweep; \
	fi
