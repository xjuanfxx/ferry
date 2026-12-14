#!/usr/bin/env bash
# Signs the Firefox extension with Mozilla and adds the .xpi to a release.
# It goes to addons.mozilla.org as a public version (AMO_CHANNEL=unlisted:
# signed only, not on the store); either way Firefox keeps it installed.
#
#     tools/sign_firefox.sh v0.4.2
#
# Needs dist/extension-firefox (python tools/pack_extension.py), GH_TOKEN,
# and AMO_JWT_ISSUER / AMO_JWT_SECRET (addons.mozilla.org API key).
# Mozilla signs each extension version once: if an earlier release already
# carries this version signed, or it is on AMO already (uploaded by hand),
# that file is used.
set -euo pipefail
tag="$1"
src=dist/extension-firefox
name=ferry-extension-firefox.xpi
out="dist/$name"
ver=$(python -c "import json,sys;print(json.load(open(sys.argv[1]))['version'])" "$src/manifest.json")
xpi_version() { python -c "import json,sys,zipfile;print(json.loads(zipfile.ZipFile(sys.argv[1]).read('manifest.json'))['version'])" "$1"; }

rm -f "$out"
tmp=$(mktemp -d)
for t in $(gh release list --limit 30 --json tagName -q '.[].tagName'); do
  [ "$t" = "$tag" ] && continue
  if gh release download "$t" -p "$name" -D "$tmp/$t" 2>/dev/null && [ "$(xpi_version "$tmp/$t/$name")" = "$ver" ]; then
    echo "Extension $ver was signed for $t: reusing it"
    cp "$tmp/$t/$name" "$out"
    break
  fi
done

here=$(dirname "$0")
if [ ! -f "$out" ]; then
  python "$here/amo_signed.py" "$ver" "$out" || rm -f "$out"
fi

older=""
if [ ! -f "$out" ]; then
  channel="${AMO_CHANNEL:-listed}"
  echo "Signing extension $ver with Mozilla ($channel)…"
  if npx --yes web-ext@8 sign \
    --channel "$channel" \
    --source-dir "$src" \
    --artifacts-dir "$tmp/signed" \
    --api-key "$AMO_JWT_ISSUER" \
    --api-secret "$AMO_JWT_SECRET" \
    --approval-timeout 1800000; then
    cp "$tmp"/signed/*.xpi "$out"
  else
    # Not signed yet (e.g. still in Mozilla's review): the newest version
    # Mozilla did sign (or else that of an earlier release), so the release
    # always has one that Firefox keeps installed. Run "Sign Firefox
    # extension" once Mozilla approves $ver to swap it in.
    if python "$here/amo_signed.py" --newest "$out"; then
      older="$(xpi_version "$out") from addons.mozilla.org"
      echo "::warning::Extension $ver isn't signed yet: using $older for now"
    fi
    [ -f "$out" ] || for t in $(gh release list --limit 30 --json tagName -q '.[].tagName'); do
      [ "$t" = "$tag" ] && continue
      if gh release download "$t" -p "$name" -D "$tmp/old-$t" 2>/dev/null; then
        cp "$tmp/old-$t/$name" "$out"
        older="$(xpi_version "$out") from $t"
        echo "::warning::Extension $ver isn't signed yet: using $older for now"
        break
      fi
    done
    [ -f "$out" ] || { echo "no signed extension to use"; exit 1; }
  fi
fi
[ -n "$older" ] || [ "$(xpi_version "$out")" = "$ver" ] || { echo "signed file has the wrong version"; exit 1; }

# Into the release, with its line in SHA256SUMS.txt.
gh release upload "$tag" "$out" --clobber
gh release download "$tag" -p SHA256SUMS.txt -D "$tmp/sums"
grep -v "  $name\$" "$tmp/sums/SHA256SUMS.txt" > "$tmp/sums/new.txt" || true
echo "$(sha256sum "$out" | cut -d' ' -f1)  $name" >> "$tmp/sums/new.txt"
mv "$tmp/sums/new.txt" "$tmp/sums/SHA256SUMS.txt"
gh release upload "$tag" "$tmp/sums/SHA256SUMS.txt" --clobber
echo "Added $name ($(xpi_version "$out")) to $tag"
