#!/usr/bin/env bash
# release-macos.sh — build, sign, notarize, staple and verify Causal Companion for macOS (S009).
#
# Signing needs no secret in the repository or the pipeline (ADR 0040): the Developer ID certificate lives in the
# login keychain, and the notarization password is an app-specific password kept in the keychain too. The four
# values come from the environment, as they are exported on the build Mac:
#
#   APPLE_SIGNING_IDENTITY  "Developer ID Application: <organisation> (<TEAMID>)"
#   APPLE_TEAM_ID           the 10-character team id
#   APPLE_ID                the developer account's email
#   APPLE_PASSWORD          read from the keychain, never typed into a file:
#                           "$(security find-generic-password -s <service> -w 2>/dev/null)"
#
# Tauri signs the .app with the hardened runtime, notarizes it and staples its ticket when these are set; this
# script then signs, notarizes and staples the DMG as well, and verifies every signature and both staples.
#
#   scripts/release-macos.sh            build, sign, notarize, staple and verify
#   scripts/release-macos.sh --check    check the certificate and the credentials with Apple; build nothing
#   scripts/release-macos.sh --verify   verify an existing build; build and send nothing
#
# RELEASE_FEATURES names cargo features to build the app with, such as `tailnet` for the app's own tailnet
# connection (S130), which is off in an ordinary build: RELEASE_FEATURES=tailnet scripts/release-macos.sh
#
# Builds are locked (S111): the window installs from its lockfile (`npm ci`, through `npm run setup`), cargo builds
# with --locked on the toolchain rust-toolchain.toml pins, and `cargo xtask sbom` writes the release's CycloneDX
# bill of materials beside the DMG, as <dmg name>.cdx.json.
#
# A build takes minutes; notarization waits on Apple, usually a few minutes more. Builds for this Mac's architecture.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUNDLE="$REPO_ROOT/target/release/bundle"
PRODUCT="Causal Companion"
MODE="${1:-build}"

fail() {
  echo "release-macos: $*" >&2
  exit 1
}

[[ "$(uname -s)" == "Darwin" ]] || fail "this builds the macOS app; run it on a Mac."

for var in APPLE_SIGNING_IDENTITY APPLE_TEAM_ID APPLE_ID APPLE_PASSWORD; do
  [[ -n "${!var:-}" ]] || fail "$var is not set. Export it as the comment at the top of this script says."
done

security find-identity -v -p codesigning | grep -qF "$APPLE_SIGNING_IDENTITY" \
  || fail "the identity \"$APPLE_SIGNING_IDENTITY\" is not in the keychain: import the Developer ID Application .p12."

check_credentials() {
  echo "==> Checking the notarization credentials with Apple..."
  xcrun notarytool history --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" \
    >/dev/null || fail "notarytool refused the credentials: make a new app-specific password at account.apple.com."
}

verify() {
  local app="$BUNDLE/macos/$PRODUCT.app"
  local dmg
  dmg="$(ls -t "$BUNDLE"/dmg/*.dmg 2>/dev/null | head -1 || true)"
  [[ -d "$app" ]] || fail "no app at $app: build first."
  [[ -n "$dmg" ]] || fail "no DMG under $BUNDLE/dmg: build first."

  echo "==> Every binary in the app is signed by the team, with a secure timestamp..."
  local unsigned=()
  while IFS= read -r -d '' f; do
    if file -b "$f" | grep -q "Mach-O"; then
      local info
      info="$(codesign -dvv "$f" 2>&1 || true)"
      if ! grep -q "TeamIdentifier=$APPLE_TEAM_ID" <<<"$info" || ! grep -q "^Timestamp=" <<<"$info" \
        || ! codesign --verify --strict "$f" >/dev/null 2>&1; then
        unsigned+=("$f")
      fi
    fi
  done < <(find "$app" -type f -print0)
  if ((${#unsigned[@]} > 0)); then
    printf '  not signed by the team, or with no timestamp: %s\n' "${unsigned[@]}" >&2
    fail "Apple would reject these; sign them before notarizing."
  fi

  echo "==> The app's signature, its notarization and Gatekeeper..."
  codesign --verify --deep --strict --verbose=2 "$app"
  xcrun stapler validate "$app" >/dev/null || fail "the app has no stapled notarization ticket."
  spctl -a -vv -t exec "$app" 2>&1 | grep -q "Notarized Developer ID" \
    || fail "Gatekeeper does not accept the app as a notarized Developer ID app."

  echo "==> The DMG's signature, its notarization and Gatekeeper..."
  codesign --verify --strict "$dmg"
  xcrun stapler validate "$dmg" >/dev/null || fail "the DMG has no stapled notarization ticket."
  spctl -a -vv -t open --context context:primary-signature "$dmg" 2>&1 | grep -q "Notarized Developer ID" \
    || fail "Gatekeeper does not accept the DMG as a notarized Developer ID image."

  [[ -f "${dmg%.dmg}.cdx.json" ]] || fail "no bill of materials beside $dmg: run cargo xtask sbom --out \"${dmg%.dmg}.cdx.json\"."

  echo "Signed, notarized and stapled: $dmg"
}

case "$MODE" in
  --check)
    check_credentials
    echo "The certificate is in the keychain and Apple accepts the credentials."
    ;;
  --verify)
    verify
    ;;
  build)
    check_credentials
    echo "==> Installing the window's packages from its lockfile, with the Word editor built from our fork..."
    (cd "$REPO_ROOT" && npm run setup)
    echo "==> Building the window and the app, locked (Tauri signs, notarizes and staples the .app)..."
    (cd "$REPO_ROOT/apps/desktop" && cargo tauri build --bundles app,dmg -- --locked ${RELEASE_FEATURES:+--features "$RELEASE_FEATURES"})
    dmg="$(ls -t "$BUNDLE"/dmg/*.dmg | head -1)"
    echo "==> Writing the bill of materials beside the DMG..."
    (cd "$REPO_ROOT" && cargo xtask sbom --out "${dmg%.dmg}.cdx.json")
    echo "==> Signing, notarizing and stapling the DMG..."
    codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$dmg"
    xcrun notarytool submit "$dmg" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" \
      --wait
    xcrun stapler staple "$dmg"
    verify
    ;;
  *)
    fail "unknown option $MODE: use --check, --verify, or nothing to build."
    ;;
esac
