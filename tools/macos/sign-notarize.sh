#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Sign the macOS binaries and libraries in DIR with the Developer ID Application certificate
# (hardened runtime, secure timestamp) and notarise them with Apple's notary service, then check
# them with Gatekeeper. Apple: "Notarizing macOS software before distribution" and
# "Customizing the notarization workflow" (developer.apple.com/documentation/security);
# `codesign --options runtime --timestamp`, `xcrun notarytool submit --wait`. A bare Mach-O
# cannot be stapled: Gatekeeper fetches the ticket online at first launch.
# Environment: MACOS_CERT_P12 (base64), MACOS_CERT_PASSWORD, APPLE_API_KEY_P8 (base64),
# APPLE_API_KEY_ID, APPLE_API_ISSUER_ID, APPLE_TEAM_ID. Without MACOS_CERT_P12 it says so and
# signs nothing (forks, pull requests); with it every step must succeed.
set -eu
DIR=$1
if [ -z "${MACOS_CERT_P12:-}" ]; then echo "sign-notarize: no certificate configured, binaries stay ad-hoc signed"; exit 0; fi
: "${MACOS_CERT_PASSWORD:?}" "${APPLE_API_KEY_P8:?}" "${APPLE_API_KEY_ID:?}" "${APPLE_API_ISSUER_ID:?}" "${APPLE_TEAM_ID:?}"
T=$(mktemp -d); KC="$T/sign.keychain-db"; KCPW=$(openssl rand -hex 24)
trap 'security delete-keychain "$KC" >/dev/null 2>&1 || true; rm -rf "$T"' EXIT
printf '%s' "$MACOS_CERT_P12" | base64 --decode > "$T/cert.p12"
printf '%s' "$APPLE_API_KEY_P8" | base64 --decode > "$T/key.p8"
security create-keychain -p "$KCPW" "$KC"
security set-keychain-settings -lut 3600 "$KC"
security unlock-keychain -p "$KCPW" "$KC"
security import "$T/cert.p12" -k "$KC" -P "$MACOS_CERT_PASSWORD" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$KCPW" "$KC" >/dev/null
security list-keychains -d user -s "$KC" $(security list-keychains -d user | tr -d '"')
ID=$(security find-identity -v -p codesigning "$KC" | grep "Developer ID Application" | grep "($APPLE_TEAM_ID)" | head -1 | sed 's/.*"\(.*\)"/\1/')
[ -n "$ID" ] || { echo "sign-notarize: no Developer ID Application identity for team $APPLE_TEAM_ID"; exit 1; }
for f in "$DIR"/*; do
  case "$(file -b "$f")" in *Mach-O*) codesign --force --options runtime --timestamp --sign "$ID" "$f"; codesign --verify --strict "$f";; esac
done
( cd "$DIR" && ditto -c -k --keepParent . "$T/notarize.zip" )
xcrun notarytool submit "$T/notarize.zip" --key "$T/key.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID" --wait --timeout 30m --output-format json > "$T/result.json"
cat "$T/result.json"
grep -q '"status" *: *"Accepted"' "$T/result.json" || { sub=$(sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p' "$T/result.json" | head -1); xcrun notarytool log "$sub" --key "$T/key.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID" || true; exit 1; }
# Gatekeeper's view, for the log: the notary's "Accepted" above is the gate (a command-line
# tool is not an app bundle, so spctl's verdict on it is informational).
for f in "$DIR"/*; do
  case "$(file -b "$f")" in *Mach-O*executable*) spctl --assess --type execute -vv "$f" 2>&1 || true;; esac
done
echo "sign-notarize: signed and notarised (Accepted)"
