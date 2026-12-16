# Build, install, package and publish wac. `make help` lists the targets.
#
# Every recipe runs as one bash script with -euo pipefail (.ONESHELL), so shell
# variables survive from line to line and any failing command stops the target.

ifeq ($(filter oneshell,$(.FEATURES)),)
$(error this Makefile needs GNU make 3.82 or newer; on macOS: brew install make, then run gmake)
endif

SHELL := bash
.SHELLFLAGS := -euo pipefail -c
.ONESHELL:
.DEFAULT_GOAL := build

.PHONY: help build debug run test fmt lint check install uninstall package package-win \
	publish fetch-skins fetch-presets fetch-avs-presets clean

# The single source of truth for the version: [workspace.package].version in Cargo.toml.
VERSION := $(firstword $(shell sed -nE 's/^version *= *"([^"]+)".*/\1/p' Cargo.toml))
ARCH := $(shell uname -m)

# Install locations: per-user under ~/.local by default; `sudo make install PREFIX=/usr/local`
# for a system install. The vis plugins always go to the user's config dir, where wac loads them.
PREFIX ?= $(HOME)/.local
PROFILE ?= release
BIN_DIR := $(PREFIX)/bin
DATA_DIR := $(PREFIX)/share/wac
APPS_DIR := $(PREFIX)/share/applications
CONFIG_HOME := $(or $(XDG_CONFIG_HOME),$(HOME)/.config)
CONFIG_DIR := $(CONFIG_HOME)/wac
VIS_DIR := $(CONFIG_DIR)/vis

# The two skins every archive ships (cyber is the default, wac the branded one); both are committed.
BUNDLED_SKINS := cyber.wsz wac.wsz

# Public skins from the Winamp Skin Museum, which serves each archive under its MD5.
# They are copyrighted by their authors, so they are downloaded, never committed.
PUBLIC_SKINS := base-2.91.wsz Winamp3_Classified_v5.5.wsz
md5_base-2.91.wsz := 5e4f10275dcb1fb211d4a8b4f1bda236
md5_Winamp3_Classified_v5.5.wsz := cd251187a5e6ff54ce938d26f1f2de02
PUBLIC_SKIN_FILES := $(addprefix skins/,$(PUBLIC_SKINS))

ifeq ($(shell uname -s),Darwin)
PLATFORM := macos
LIB_EXT := dylib
ARCHIVE_EXT := tar.gz
RUNTIME := Requires macOS (audio via CoreAudio).
SHA256 := shasum -a 256
else
PLATFORM := linux
LIB_EXT := so
ARCHIVE_EXT := zip
RUNTIME := Requires a Wayland session and ALSA at runtime.
SHA256 := sha256sum
endif

WIN_TARGET := x86_64-pc-windows-gnu

# Stages the files every archive shares into $stage: the vis plugins (from $bin, named
# <$lib_prefix><plugin>.<$lib_ext>) with both preset sets, the bundled skins, the demo track
# and the README. A missing piece is an error: silently skipping one is how a release once
# went out without MilkDrop.
define stage_payload
echo ">> staging $$stage…"
rm -rf "$$stage"
mkdir -p "$$stage/skins" "$$stage/vis"
for p in avs milkdrop; do
    case $$p in avs) ext=avs ;; milkdrop) ext=milk ;; esac
    lib="$$bin/$$lib_prefix$$p.$$lib_ext"
    [[ -f $$lib ]] || { echo "error: $$lib not built" >&2; exit 1; }
    cp "$$lib" "$$stage/vis/"
    compgen -G "$$p/presets/*.$$ext" >/dev/null || { echo "error: no .$$ext presets in $$p/presets/" >&2; exit 1; }
    mkdir -p "$$stage/vis/$$p/presets"
    cp "$$p"/presets/*."$$ext" "$$stage/vis/$$p/presets/"
done
for s in $(BUNDLED_SKINS); do cp "skins/$$s" "$$stage/skins/"; done
cp assets/demo.mp3 README.md "$$stage/"
endef

# Replaces the line of dist/$archive in dist/SHA256SUMS and keeps the other platforms' lines,
# so archives built on different machines in any order converge on one complete file.
define update_sums
echo ">> updating dist/SHA256SUMS…"
(
    cd dist
    touch SHA256SUMS
    grep -v " $$archive\$$" SHA256SUMS >SHA256SUMS.tmp || true
    $(SHA256) "$$archive" >>SHA256SUMS.tmp
    LC_ALL=C sort -k2 SHA256SUMS.tmp >SHA256SUMS
    rm SHA256SUMS.tmp
)
echo
echo "packaged: dist/$$archive"
ls -lh "dist/$$archive"
endef

help:  ## List the targets
	@awk -F':.*## ' '/^[a-z-]+:.*## / { printf "  %-18s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

build:  ## Release build of the workspace: target/release/wac plus the AVS and MilkDrop plugins
	cargo build --release --workspace

debug:  ## Debug build of the workspace
	cargo build --workspace

run:  ## Run the app (debug)
	cargo run -p app

test:  ## Run all tests
	cargo test

fmt:  ## Format the code
	cargo fmt

lint:  ## Clippy on all targets
	cargo clippy --all-targets

check: fmt lint test  ## fmt + clippy + test

install: $(PUBLIC_SKIN_FILES)  ## Install the built binary, skins, launcher and vis plugins (PREFIX, PROFILE, NO_VIS=1, NO_PRESETS=1)
	@binary=target/$(PROFILE)/wac
	[[ -x $$binary ]] || { echo "error: $$binary not found, run make build first" >&2; exit 1; }
	echo ">> installing to $(PREFIX)"
	install -Dm755 "$$binary" "$(BIN_DIR)/wac"
	install -Dm644 $(PUBLIC_SKIN_FILES) -t "$(DATA_DIR)/skins"
	# wac's built-in default skin is relative to the working directory, which a menu launch
	# lacks, so the launcher names the installed skin explicitly.
	install -d "$(APPS_DIR)"
	sed -e 's|@BIN@|$(BIN_DIR)/wac|' -e 's|@SKIN@|$(DATA_DIR)/skins/base-2.91.wsz|' \
	    packaging/wac.desktop.in >"$(APPS_DIR)/wac.desktop"
	echo "  $(BIN_DIR)/wac"
	echo "  $(DATA_DIR)/skins/"
	echo "  $(APPS_DIR)/wac.desktop"
	# The plugins self-seed their presets on first run too; installing them up front makes
	# them present before the first launch.
	for p in avs milkdrop; do
	    case $$p in avs) ext=avs ;; milkdrop) ext=milk ;; esac
	    lib=target/$(PROFILE)/lib$$p.so
	    if [[ -z "$(NO_VIS)" && -f $$lib ]]; then
	        install -Dm755 "$$lib" "$(VIS_DIR)/lib$$p.so"
	        echo "  $(VIS_DIR)/lib$$p.so"
	    fi
	    if [[ -z "$(NO_PRESETS)" ]] && compgen -G "$$p/presets/*.$$ext" >/dev/null; then
	        install -Dm644 "$$p"/presets/*."$$ext" -t "$(VIS_DIR)/$$p/presets"
	        echo "  $(VIS_DIR)/$$p/presets/"
	    fi
	done
	command -v update-desktop-database >/dev/null && update-desktop-database "$(APPS_DIR)" 2>/dev/null || true
	case ":$$PATH:" in
	    *":$(BIN_DIR):"*) ;;
	    *) echo "note: $(BIN_DIR) is not on your PATH, add it to run wac directly" ;;
	esac

uninstall:  ## Remove what make install put in place (same PREFIX); the config stays
	rm -fv "$(BIN_DIR)/wac" "$(APPS_DIR)/wac.desktop" "$(VIS_DIR)/libavs.so" "$(VIS_DIR)/libmilkdrop.so"
	rm -rfv "$(DATA_DIR)"
	command -v update-desktop-database >/dev/null && update-desktop-database "$(APPS_DIR)" 2>/dev/null || true
	echo "uninstalled (config in $(CONFIG_DIR) left intact)"

package: build  ## Run-in-place archive for this OS: dist/wac-<version>-<arch>-<linux|macos>.<zip|tar.gz>
	@name=wac-$(VERSION)-$(ARCH)-$(PLATFORM)
	stage=dist/$$name bin=target/release lib_prefix=lib lib_ext=$(LIB_EXT)
	$(stage_payload)
	cp target/release/wac packaging/fetch-presets.sh "$$stage/"
	sed -e 's|@VERSION@|$(VERSION)|' -e 's|@PLATFORM@|$(PLATFORM)|' -e 's|@RUNTIME@|$(RUNTIME)|' \
	    -e 's|@DYLIB@|$(LIB_EXT)|' packaging/INSTALL.in >"$$stage/INSTALL"
	archive=$$name.$(ARCHIVE_EXT)
	rm -f "dist/$$archive"
ifeq ($(ARCHIVE_EXT),zip)
	command -v zip >/dev/null || { echo "error: zip not found (Arch: sudo pacman -S zip)" >&2; exit 1; }
	(cd dist && zip -qry "$$archive" "$$name")
else
	tar -C dist -czf "dist/$$archive" "$$name"
endif
	rm -rf "$$stage"
	$(update_sums)

# Without WIN_BIN this cross-builds, which needs `rustup target add x86_64-pc-windows-gnu` and the
# mingw-w64 gcc (Arch: mingw-w64-gcc); libopus is built with CMake and that compiler, and the .exe
# can only be tested on real Windows. WIN_BIN=<dir> packs a native MSVC release build instead,
# copied from a Windows machine: the directory holding wac.exe, avs.dll and milkdrop.dll.
package-win:  ## Windows archive dist/wac-<version>-x86_64-windows.zip (cross-built, or WIN_BIN=<dir> of a native build)
ifeq ($(WIN_BIN),)
	@echo ">> cross-building release for $(WIN_TARGET)…"
	CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$${CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER:-x86_64-w64-mingw32-gcc}" \
	    cargo build --release --workspace --target $(WIN_TARGET)
	bin=target/$(WIN_TARGET)/release built="cross-compiled on Linux ($(WIN_TARGET))"
else
	@bin="$(WIN_BIN)" built="compiled natively with MSVC (x86_64-pc-windows-msvc)"
	[[ -f $$bin/wac.exe ]] || { echo "error: $$bin/wac.exe not found" >&2; exit 1; }
endif
	name=wac-$(VERSION)-x86_64-windows
	stage=dist/$$name lib_prefix= lib_ext=dll
	$(stage_payload)
	cp "$$bin/wac.exe" packaging/fetch-presets.ps1 "$$stage/"
	sed -e 's|@VERSION@|$(VERSION)|' -e "s|@BUILT@|$$built|" packaging/INSTALL-windows.txt.in >"$$stage/INSTALL.txt"
	archive=$$name.zip
	rm -f "dist/$$archive"
	(cd dist && zip -qr "$$archive" "$$name")
	rm -rf "$$stage"
	$(update_sums)

# Creates the GitHub release v<VERSION> for a tag already pushed to origin, with the text of
# dist/RELEASE_NOTES_v<VERSION>.md, and uploads the archives dist/SHA256SUMS lists for that
# version plus SHA256SUMS itself. The token comes from $GITHUB_TOKEN, else from
# ~/.config/github/token, and needs "Contents: Read and write" on the repository (classic
# token: scope "repo").
publish:  ## Publish the GitHub release of the pushed tag v<version> (VERSION=x.y.z for another)
	@die() { echo "error: $$*" >&2; exit 1; }
	for tool in curl jq; do command -v $$tool >/dev/null || die "$$tool not found"; done
	tag=v$(VERSION)
	notes=dist/RELEASE_NOTES_$$tag.md
	[[ -f $$notes ]] || die "$$notes missing"
	token_file=$(CONFIG_HOME)/github/token
	token=$${GITHUB_TOKEN:-}
	if [[ -z $$token ]]; then
	    [[ -f $$token_file ]] || die "no token: set GITHUB_TOKEN or store it in $$token_file"
	    token=$$(tr -d '[:space:]' <"$$token_file")
	fi
	[[ -n $$token ]] || die "the token is empty"
	# owner/repo from the origin URL (git@github.com:o/r.git or https://github.com/o/r).
	origin=$$(git remote get-url origin)
	repo=$$(sed -E 's#^(git@github\.com:|https://github\.com/)##; s#\.git$$##' <<<"$$origin")
	[[ $$repo =~ ^[^/]+/[^/]+$$ && $$origin == *github.com* ]] || die "origin is not a GitHub repo: $$origin"
	mapfile -t assets < <(awk -v v="wac-$(VERSION)-" 'index($$2, v) == 1 { print "dist/" $$2 }' dist/SHA256SUMS)
	(( $${#assets[@]} > 0 )) || die "dist/SHA256SUMS lists no archive of $(VERSION)"
	assets+=(dist/SHA256SUMS)
	for f in "$${assets[@]}"; do [[ -f $$f ]] || die "$$f missing"; done
	(cd dist && sha256sum --quiet -c --ignore-missing SHA256SUMS) || die "checksums do not match"
	api() {
	    curl -fsS -H "Authorization: Bearer $$token" -H "Accept: application/vnd.github+json" \
	        -H "X-GitHub-Api-Version: 2022-11-28" "$$@"
	}
	# Without the tag on GitHub, the API would invent one on the default branch's head.
	api "https://api.github.com/repos/$$repo/git/ref/tags/$$tag" >/dev/null 2>&1 \
	    || die "tag $$tag is not on GitHub yet, push it first: git push origin $$tag"
	echo ">> creating release $$tag on $$repo…"
	body=$$(jq -n --arg tag "$$tag" --arg name "wac $$tag" --rawfile body "$$notes" \
	    '{tag_name: $$tag, name: $$name, body: $$body, draft: false, prerelease: false}')
	release=$$(api -X POST "https://api.github.com/repos/$$repo/releases" -d "$$body") \
	    || die "creating the release failed (does $$tag already have a release? may the token write?)"
	id=$$(jq -r .id <<<"$$release")
	url=$$(jq -r .html_url <<<"$$release")
	for f in "$${assets[@]}"; do
	    name=$$(basename "$$f")
	    case $$name in
	        *.zip) type=application/zip ;;
	        *.tar.gz) type=application/gzip ;;
	        *) type=text/plain ;;
	    esac
	    echo ">> uploading $$name…"
	    api -X POST -H "Content-Type: $$type" --data-binary "@$$f" \
	        "https://uploads.github.com/repos/$$repo/releases/$$id/assets?name=$$name" >/dev/null \
	        || die "uploading $$name failed; the release exists at $$url, finish it in the web UI"
	done
	echo
	echo "published: $$url"

fetch-skins: $(PUBLIC_SKIN_FILES)  ## Download the public default skins into skins/

$(PUBLIC_SKIN_FILES): skins/%:
	@md5=$(md5_$*)
	echo ">> fetching $*"
	curl -fSL --retry 3 -o "$@.part" "https://r2.webampskins.org/skins/$$md5.wsz"
	got=$$(md5sum "$@.part" | cut -d' ' -f1)
	[[ $$got == "$$md5" ]] || { rm -f "$@.part"; echo "error: $* checksum mismatch (got $$got, want $$md5)" >&2; exit 1; }
	mv "$@.part" "$@"

fetch-presets:  ## Download the classic MilkDrop presets into the config dir (CREAM=1 adds ~9700 more)
	packaging/fetch-presets.sh $(if $(CREAM),--cream)

# Third-party presets from visbot/vis_avs to test the AVS engine against real content; they
# go to the gitignored avs/presets-test/ and the runtime preset dir, and are never shipped.
fetch-avs-presets:  ## Download the classic AVS presets for local testing only
	@dest=avs/presets-test runtime=$(VIS_DIR)/avs/presets
	api=https://api.github.com/repos/visbot/vis_avs/contents/avs/vis_avs/presets
	mkdir -p "$$dest" "$$runtime"
	echo ">> listing $$api"
	count=0
	while IFS= read -r url; do
	    name=$$(basename "$$url" | sed 's/%20/ /g')
	    curl -fsSL -H 'User-Agent: wac-fetch-avs-presets' "$$url" -o "$$dest/$$name"
	    count=$$((count + 1))
	done < <(curl -fsSL -H 'User-Agent: wac-fetch-avs-presets' "$$api" \
	    | grep -oE '"download_url": *"[^"]+\.avs"' | sed -E 's/.*"(https[^"]+)"/\1/')
	cp "$$dest"/*.avs "$$runtime"/
	echo "fetched $$count presets into $$dest and $$runtime"

clean:  ## Remove build artifacts and leftover staging dirs (the committed archives in dist/ stay)
	cargo clean
	rm -rf dist/wac-*/
