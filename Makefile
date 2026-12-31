NEW_CRATES := -p mirror-input -p skydive-session -p mirror-helper
APP := dist/AgentMobile.app

.DEFAULT_GOAL := help
.PHONY: help doctor helper tools app app-intel run demo test test-rust test-swift test-android lint icon clean

help:
	@echo "make doctor  check the tools and print the fix for each missing one"
	@echo "make app     build and sign $(APP)"
	@echo "make app-intel  the same for Intel Macs, in dist/x86_64"
	@echo "make run     build, then open the app (closes a running copy)"
	@echo "make demo    build, then open the app with a simulated iPhone"
	@echo "make helper  debug build of mirror-helper only"
	@echo "make tools   debug build of mirror-helper and agent-mobile"
	@echo "make test    the suites side by side (test-rust, test-swift, test-android)"
	@echo "make lint    rustfmt, clippy, plists, shell syntax and the Android jar"
	@echo "make icon    redraw app/Support/AppIcon.icns"
	@echo "make clean   remove build output"

doctor:
	@scripts/doctor.sh

helper:
	cargo build --locked -p mirror-helper

# What the app needs to serve an agent.
tools:
	cargo build --locked -p mirror-helper -p agent-mobile-cli

app: doctor
	scripts/build-app.sh

app-intel: doctor
	scripts/build-app.sh x86_64

# `open` gives the app its own camera permission. Run from a shell it would inherit the terminal's.
run: app
	@if pkill -x AgentMobile; then sleep 1; fi
	open $(APP)

demo: app
	open -n $(APP) --args --demo

test:
	@$(MAKE) -j3 test-rust test-swift test-android

test-rust:
	cargo test --locked --workspace --all-targets --no-fail-fast

# Its own scratch path, because Xcode and Command Line Tools cannot share compiled modules.
# The app tests also run against the helper with its simulated phone, and with a real `agent-mobile mcp`.
test-swift: tools
	@dir="$$(scripts/xcode-dir.sh)" && \
	DEVELOPER_DIR="$$dir" swift test --package-path app --scratch-path app/.build/test

# The part that runs on an Android phone. Skipped without a JDK.
test-android:
	android/test.sh

lint:
	cargo fmt --all --check
	cargo clippy --locked $(NEW_CRATES) --all-targets -- -D warnings
	plutil -lint -s app/Support/Info.plist app/Support/AgentMobile.entitlements app/Support/*.lproj/*.strings
	android/build.sh --check
	android/draft/build.sh --check
	@for script in scripts/*.sh android/*.sh android/*/*.sh; do bash -n "$$script" || exit 1; done

icon:
	swift scripts/make-icon.swift app/Support/AppIcon.icns

clean:
	cargo clean
	rm -rf dist app/.build
