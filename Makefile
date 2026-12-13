# wabhoa CLI — task runner: build/test/lint/fmt/clean/install, a cheap `smoke`
# check, and an aggregate `verify` gate. Thin wrappers over cargo so a green
# local run predicts a green CI run.

BIN := wabhoa
CARGO := cargo

.PHONY: all build release test lint fmt fmt-check clean install deps smoke verify dev

all: verify

build:
	$(CARGO) build

release:
	$(CARGO) build --release

# `test-keys` keeps the black-box tests' keychain in files; a release has none of it.
test:
	$(CARGO) test --all --features test-keys

lint:
	$(CARGO) clippy --all-targets --features test-keys -- -D warnings
	$(CARGO) clippy -- -D warnings

fmt:
	$(CARGO) fmt --all

fmt-check:
	$(CARGO) fmt --all -- --check

clean:
	$(CARGO) clean

# `cargo install` ad-hoc signs, which gives the binary a *new* code identity
# every time. macOS scopes keychain "Always Allow" grants to that identity, so
# an unsigned reinstall silently revokes them and the next run prompts again.
# Re-signing with the stable shared identity keeps one grant valid across every
# future install.
# `--locked` builds from Cargo.lock, the versions `verify` tested; without it
# `cargo install` re-resolves to the newest semver-compatible crates.
install: SIGN_TARGET = $${CARGO_INSTALL_ROOT:-$$HOME/.cargo}/bin/$(BIN)
install:
	$(CARGO) install --locked --path . --force
	@$(SIGN)

deps:
	$(CARGO) fetch

# Debug build re-signed with the same stable identity, so the dev loop doesn't
# re-prompt either.
dev: SIGN_TARGET = target/debug/$(BIN)
dev:
	cargo build
	@$(SIGN)

# Shared re-signing step. No-ops with a note when the helper or identity is
# absent (CI, Linux, a fresh machine that hasn't run setup-dev-signing.sh).
define SIGN
if [ -x "$$HOME/Dev/cli-common/scripts/dev-sign.sh" ]; then \
	"$$HOME/Dev/cli-common/scripts/dev-sign.sh" "$(SIGN_TARGET)"; \
else echo "cli-common/scripts/dev-sign.sh not found — $(SIGN_TARGET) left ad-hoc signed"; fi
endef

# Cheap sanity checks needing no config or network: version, help, the commands
# that answer without a session, no tests' key store in a plain build, and an
# account command without --profile stopping at exit 2 before any key is read.
# The binary runs with a home of its own; cargo keeps the real one.
SMOKE_ENV = HOME=$(CURDIR)/target/smoke/home XDG_CONFIG_HOME=$(CURDIR)/target/smoke/config
smoke: release
	@! grep -aq WABHOA_TEST_KEYS target/release/$(BIN)
	@! grep -aq WABHOA_TEST_NOW target/release/$(BIN)
	$(SMOKE_ENV) ./target/release/$(BIN) --version
	$(SMOKE_ENV) ./target/release/$(BIN) --help > /dev/null
	$(SMOKE_ENV) ./target/release/$(BIN) info > /dev/null
	$(SMOKE_ENV) ./target/release/$(BIN) writes > /dev/null
	@set +e; $(SMOKE_ENV) ./target/release/$(BIN) summary >/dev/null 2>&1; code=$$?; set -e; test $$code -eq 2

verify: fmt-check lint test smoke
