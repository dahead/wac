# Releasing wac

How to cut a tagged release on Codeberg with prebuilt Linux + Windows archives.
Releases are created **manually in the Codeberg web UI** (no `tea`/forgejo CLI is
set up); this repo only produces the artifacts. `dist/` is gitignored — the
archives and checksums are never committed.

## 1. Version

The single source of truth is `[workspace.package].version` in the root
`Cargo.toml`. Bump it if needed (e.g. `0.1.0` → `0.2.0`); all packaging scripts
read it. The git tag is `v<version>` (e.g. `v0.1.0`).

## 2. Build the archives

Both scripts read the version from `Cargo.toml` and emit run-in-place archives
under `dist/` (binary + the two skins + `demo.mp3` + AVS plugin/presets +
README/INSTALL).

```bash
scripts/package.sh            # -> dist/wac-<version>-<arch>-linux.tar.gz
                              #    (on macOS: -macos.tar.gz; CoreAudio)
scripts/package-win-cross.sh  # -> dist/wac-<version>-x86_64-windows.zip
```

**Windows is cross-compiled from Linux** (`x86_64-pc-windows-gnu`). One-time prereqs:

```bash
rustup target add x86_64-pc-windows-gnu
sudo pacman -S mingw-w64-gcc          # Arch; provides x86_64-w64-mingw32-gcc
```

The whole dependency chain is pure Rust for the Windows target (cpal→WASAPI,
wgpu→windows-rs/ash, symphonia/zip/image), so the mingw linker is the only C
tooling needed. The `.exe` builds as a valid PE32+ but is **not functionally
tested on real Windows** by this process — say so in the release notes (or test
it on Windows / in a container first). A native Windows build instead uses
`scripts/package.ps1` (PowerShell).

## 3. Checksums

```bash
cd dist
sha256sum wac-<version>-*-linux.tar.gz wac-<version>-x86_64-windows.zip > SHA256SUMS
sha256sum -c SHA256SUMS        # verify
```

Regenerate `SHA256SUMS` whenever you rebuild an archive — the hashes change.

## 4. Tag

Agent commits/tags are unsigned; the user signs and pushes with their own SSH key.

```bash
git tag -a v<version> -m "wac v<version>"
git push origin v<version>
```

If you rebuilt the artifacts after tagging, move the tag onto the final commit:
`git tag -d v<version> && git tag -a v<version> -m "wac v<version>"`.

## 5. Publish on Codeberg

Codeberg → repo `dahead/wac` → **Releases → New Release** → select tag
`v<version>` → paste release notes → attach all three files from `dist/`:

- `wac-<version>-x86_64-linux.tar.gz`
- `wac-<version>-x86_64-windows.zip`
- `SHA256SUMS`

## Notes content

Keep a short feature summary, the download table, and per-platform run-in-place
instructions (Linux: Wayland + ALSA at runtime; Windows: double-click `wac.exe`).
See `dist/RELEASE_NOTES_v0.1.0.md` (generated, not committed) as a template.
