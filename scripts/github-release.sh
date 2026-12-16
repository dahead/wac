#!/usr/bin/env bash
# Publish a GitHub release for an already pushed tag, with curl and the REST API
# (no GitHub CLI): creates release v<version> from dist/RELEASE_NOTES_v<version>.md
# and uploads the archives and SHA256SUMS that dist/SHA256SUMS lists for <version>.
#
# Usage: scripts/github-release.sh [version]   (default: the workspace version)
#
# The token is read from $GITHUB_TOKEN, else from ~/.config/github/token (mode 600).
# It needs write access to the repository's contents ("Contents: Read and write"
# for a fine-grained token, scope "repo" for a classic one).
# Needs curl and jq.
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

die() { echo "error: $*" >&2; exit 1; }
for tool in curl jq; do
    command -v "$tool" >/dev/null || die "$tool not found"
done

version="${1:-$(grep -E '^version' Cargo.toml | head -1 | cut -d'"' -f2)}"
tag="v$version"
notes="dist/RELEASE_NOTES_$tag.md"
[[ -f "$notes" ]] || die "$notes missing"

token_file="${XDG_CONFIG_HOME:-$HOME/.config}/github/token"
token="${GITHUB_TOKEN:-}"
if [[ -z "$token" ]]; then
    [[ -f "$token_file" ]] || die "no token: set GITHUB_TOKEN or store it in $token_file"
    token="$(tr -d '[:space:]' <"$token_file")"
fi
[[ -n "$token" ]] || die "the token is empty"

# owner/repo from the origin URL (git@github.com:o/r.git or https://github.com/o/r).
origin="$(git remote get-url origin)"
repo="$(sed -E 's#^(git@github\.com:|https://github\.com/)##; s#\.git$##' <<<"$origin")"
[[ "$repo" =~ ^[^/]+/[^/]+$ && "$origin" == *github.com* ]] || die "origin is not a GitHub repo: $origin"

# Archives of this version, as listed in SHA256SUMS, plus SHA256SUMS itself.
mapfile -t assets < <(awk -v v="wac-$version-" 'index($2, v) == 1 { print "dist/" $2 }' dist/SHA256SUMS)
[[ ${#assets[@]} -gt 0 ]] || die "dist/SHA256SUMS lists no archive of $version"
assets+=(dist/SHA256SUMS)
for f in "${assets[@]}"; do [[ -f "$f" ]] || die "$f missing"; done
( cd dist && sha256sum --quiet -c --ignore-missing SHA256SUMS ) || die "checksums do not match"

api() {
    curl -fsS -H "Authorization: Bearer $token" \
        -H "Accept: application/vnd.github+json" \
        -H "X-GitHub-Api-Version: 2022-11-28" "$@"
}

# Without the tag on GitHub, the API would invent one on the default branch's head.
api "https://api.github.com/repos/$repo/git/ref/tags/$tag" >/dev/null 2>&1 \
    || die "tag $tag is not on GitHub yet — push it first: git push origin $tag"

echo ">> creating release $tag on $repo…"
body="$(jq -n --arg tag "$tag" --arg name "wac $tag" --rawfile body "$notes" \
    '{tag_name: $tag, name: $name, body: $body, draft: false, prerelease: false}')"
release="$(api -X POST "https://api.github.com/repos/$repo/releases" -d "$body")" \
    || die "creating the release failed (does $tag already have a release? is the token allowed to write?)"
id="$(jq -r .id <<<"$release")"
url="$(jq -r .html_url <<<"$release")"

for f in "${assets[@]}"; do
    name="$(basename "$f")"
    case "$name" in
        *.zip) type=application/zip ;;
        *.tar.gz) type=application/gzip ;;
        *) type=text/plain ;;
    esac
    echo ">> uploading $name…"
    api -X POST -H "Content-Type: $type" --data-binary "@$f" \
        "https://uploads.github.com/repos/$repo/releases/$id/assets?name=$name" >/dev/null \
        || die "uploading $name failed; the release exists at $url, finish it in the web UI"
done

echo
echo "published: $url"
