# Releasing wac

How to cut a tagged release on Codeberg with prebuilt Linux + Windows + macOS
archives. Releases are created **manually in the Codeberg web UI** (no
`tea`/forgejo CLI is set up). The archives and `SHA256SUMS` are **committed
under `dist/`** (not gitignored), so the repo itself offers the prebuilt
downloads; the web release additionally attaches them to the tag.

## Which target builds what

| Platform | Command (build + archive)            | Artifact |
|----------|--------------------------------------|----------|
| Linux    | `make package`                       | `dist/wac-<ver>-<arch>-linux.zip` |
| Windows  | `make package-win` (on Linux)        | `dist/wac-<ver>-x86_64-windows.zip` |
| macOS    | `gmake package` (GNU make ≥ 3.82)    | `dist/wac-<ver>-<arch>-macos.tar.gz` |

`make package` detects macOS vs Linux. `make package-win` cross-compiles
(`x86_64-pc-windows-gnu`) on a Linux machine with the mingw toolchain; one-time
prereqs (Arch): `rustup target add x86_64-pc-windows-gnu` and
`sudo pacman -S mingw-w64-gcc`. The resulting `.exe` is a valid PE32+ but is
**not functionally tested on real Windows** by this process. For a native MSVC
build, run `cargo build --release --workspace --locked` on Windows, copy
`wac.exe`, `avs.dll` and `milkdrop.dll` from `target\release\` into one
directory on the Linux machine and run `make package-win WIN_BIN=<that dir>`.

Every archive is run-in-place and contains: the binary, the two bundled skins,
`demo.mp3`, the AVS + MilkDrop visualizer plugins under `vis/` with both
bundled preset sets (`vis/avs/presets/`, `vis/milkdrop/presets/`), README, an
INSTALL note and the MilkDrop preset downloader (`fetch-presets.sh`, on Windows
`fetch-presets.ps1`). The INSTALL texts and the downloaders live in `packaging/`.

## 1. Version

The single source of truth is `[workspace.package].version` in the root
`Cargo.toml`. Bump it if needed (e.g. `0.1.0` → `0.2.0`); the Makefile reads
it. The git tag is `v<version>` (e.g. `v0.1.0`).

## 2. Build the archives

Run the package target for each platform (see table above). Each run also
**updates `dist/SHA256SUMS` automatically**: it replaces its own artifact's
line and keeps the other platforms' lines, so building the three archives on
three machines in any order converges on a complete, correct sums file.

Verify at the end (Linux/macOS):

```bash
cd dist && sha256sum -c SHA256SUMS   # macOS: shasum -a 256 -c SHA256SUMS
```

## 3. Commit the artifacts

Commit the rebuilt archives + `SHA256SUMS` under `dist/` (from each build
machine, or collected onto one). `dist/` is tracked; the temporary staging
directories `make package` creates there are self-deleting.

## 4. Tag

Agent commits/tags are unsigned; the user signs and pushes with their own SSH key.

```bash
git tag -a v<version> -m "wac v<version>"
git push origin v<version>
```

If you rebuilt the artifacts after tagging, move the tag onto the final commit:
`git tag -d v<version> && git tag -a v<version> -m "wac v<version>"`.

## 5. Publish on GitHub

The `origin` remote is GitHub (`dahead/wac`). Push the commit and the tag
first (`git push origin main && git push origin v<version>`), then either use
the web UI — repo → **Releases → Draft a new release** → select tag
`v<version>` → paste `dist/RELEASE_NOTES_v<version>.md` → attach the files
below — or let `make publish` (`make publish VERSION=<version>` for another
version) do it through the REST API with curl and jq. It reads a token from
`$GITHUB_TOKEN` or `~/.config/github/token` (fine-grained: "Contents: Read and write" on the repo;
classic: scope `repo`). Store the token once without it entering the shell
history:

```bash
mkdir -p ~/.config/github && (umask 077; cat > ~/.config/github/token)
# paste the token, Enter, then Ctrl+D
```

Files to attach (macOS only when built on a Mac):

- `wac-<version>-x86_64-linux.zip`
- `wac-<version>-x86_64-windows.zip`
- `wac-<version>-<arch>-macos.tar.gz`
- `SHA256SUMS`

Codeberg takes the same files through **Releases → New Release** in its web UI.

## Notes content

Keep a short feature summary, the download table, and per-platform run-in-place
instructions (Linux: Wayland + ALSA at runtime; Windows: double-click `wac.exe`;
macOS: CoreAudio). The previous `dist/RELEASE_NOTES_v<version>.md` is the template.
