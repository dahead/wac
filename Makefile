# Convenience wrapper around scripts/ and cargo. See scripts/*.sh for details.
.PHONY: build debug run test fmt lint check install uninstall package clean fetch-skins

build:        ## Release build (workspace + example plugin)
	scripts/build.sh

fetch-skins:  ## Download the public default skins into skins/
	scripts/fetch-skins.sh

debug:        ## Debug build
	scripts/build.sh --debug

run:          ## Run the app (debug)
	cargo run -p app

test:         ## Run all tests
	cargo test

fmt:          ## Format
	cargo fmt

lint:         ## Clippy (all targets)
	cargo clippy --all-targets

check: fmt lint test  ## fmt + clippy + test

install:      ## Install per-user (PREFIX=/usr/local for system)
	scripts/install.sh

uninstall:    ## Remove the install
	scripts/uninstall.sh

package:      ## Build a release tarball under dist/
	scripts/package.sh

clean:        ## Remove build artifacts
	cargo clean
	rm -rf dist
