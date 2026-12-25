#!/usr/bin/env bash
# Signs a draft release made by the Release workflow and publishes it. I run it on my own computer:
#   scripts/sign-release.sh <tag, e.g. v1.0.0-pre.1> <private key file>
# Needs gh (signed in) and openssl 3. The key never goes to GitHub: only SHA256SUMS.sig does.
# A new key (once, kept offline): openssl genpkey -algorithm ed25519 -out drl-release.key
#   and its public half in the repository: openssl pkey -in drl-release.key -pubout >> dist/release-key.pem
#   and the same lines in RELEASE_KEY of dist/decky-reloaded.sh. A version takes releases signed with any key it has, so
#   a spare key helps only those who have a version with it: add it before the first one is lost.
set -euo pipefail
TAG="${1:?tag}" KEY="${2:?private key file}"
REPO="${DRL_REPO:-DeckyReloaded/decky-reloaded}"
PUBLIC="$(dirname "$0")/../dist/release-key.pem"
W="$(mktemp -d)"
trap 'rm -rf "$W"' EXIT

[ "$(gh release view "$TAG" -R "$REPO" --json isDraft -q .isDraft)" = true ] || { echo "$TAG is no draft release"; exit 1; }
gh release download "$TAG" -R "$REPO" -p SHA256SUMS -D "$W"
# every file of the release is in SHA256SUMS with the checksum GitHub has for it, and nothing else is
gh release view "$TAG" -R "$REPO" --json assets \
    -q '.assets[] | select(.name != "SHA256SUMS" and .name != "SHA256SUMS.sig") | "\(.digest | ltrimstr("sha256:"))  \(.name)"' \
    | sort >"$W/github"
sort "$W/SHA256SUMS" | diff - "$W/github" || { echo "SHA256SUMS does not match the files of $TAG"; exit 1; }
cat "$W/SHA256SUMS"

openssl pkeyutl -sign -inkey "$KEY" -rawin -in "$W/SHA256SUMS" -out "$W/SHA256SUMS.sig"
public="$(openssl pkey -in "$KEY" -pubout | tr -d '\r')"  # openssl of Git for Windows ends lines with CRLF
[[ "$(<"$PUBLIC")"$'\n' == *"$public"$'\n'* ]] || { echo "this key is not in dist/release-key.pem"; exit 1; }
printf '%s\n' "$public" >"$W/public.pem"
openssl pkeyutl -verify -pubin -inkey "$W/public.pem" -rawin -in "$W/SHA256SUMS" -sigfile "$W/SHA256SUMS.sig" >/dev/null
read -rp "Publish $TAG? [y/N] " answer
[[ "$answer" = [yY]* ]] || exit 1
gh release upload "$TAG" -R "$REPO" "$W/SHA256SUMS.sig"
gh release edit "$TAG" -R "$REPO" --draft=false
echo "$TAG is signed and published."
