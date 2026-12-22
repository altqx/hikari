#!/bin/bash
# Run as root in archlinux:latest:
#   aur-test.sh --dist <dir> --version <V> [--expect-version-switch] [--published]
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
src=$(cd "$here/../../.." && pwd)
dist='' version='' expect_version=0 published=0
while [ $# -gt 0 ]; do
    case "$1" in
        --dist) dist=$2; shift 2 ;;
        --version) version=$2; shift 2 ;;
        --expect-version-switch) expect_version=1; shift ;;
        --published) published=1; shift ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
pass() { echo "PASS: $*"; }
skip() { echo "SKIP: $*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }

tarball=$dist/hikarisub-$version-linux-x86_64.tar.gz
[ $published = 1 ] || [ -f "$tarball" ] || fail "no $tarball"

pacman -Syu --noconfirm --needed base-devel namcap sudo python xorg-server-xvfb xorg-xauth ttf-dejavu mesa vulkan-icd-loader vulkan-swrast dbus desktop-file-utils appstream xdg-utils \
    > /dev/null
id builder > /dev/null 2>&1 || useradd -m builder
printf 'builder ALL=(ALL) NOPASSWD: /usr/bin/pacman\n' > /etc/sudoers.d/builder
chmod 0440 /etc/sudoers.d/builder
id tester > /dev/null 2>&1 || useradd -m tester
runuser -u tester -- sh -c 'mkdir -p ~/.local/share && echo keep > ~/.local/share/hikari-test-marker'

work=/home/builder/aur
rm -rf "$work" && mkdir -p "$work/src" && cp -r "$src/packaging" "$src/tools" "$work/src/"
if [ $published = 1 ]; then
    curl -fsSL -o "$work/release.tar.gz" \
        "https://github.com/altqx/hikari/releases/download/v$version/hikarisub-$version-linux-x86_64.tar.gz"
    tarball=$work/release.tar.gz
else
    cp "$tarball" "$work/"
    tarball=$work/${tarball##*/}
fi
chown -R builder "$work"

pkgver=$("$work/src/packaging/linux/aur/render-pkgbuild.sh" --pkgver "$version")
runuser -u builder -- "$work/src/packaging/linux/aur/render-pkgbuild.sh" --offline hikarisub-beta-bin "$version" \
    "$tarball" "$work/pkg"
cat "$work/pkg/PKGBUILD"
grep -q "^pkgver=$pkgver\$" "$work/pkg/PKGBUILD" || fail "pkgver"
grep -q "^_version=$version\$" "$work/pkg/PKGBUILD" || fail "_version"
grep -q "^sha256sums=('$(sha256sum "$tarball" | cut -d' ' -f1)')\$" "$work/pkg/PKGBUILD" || fail "sha256sums"
pass "rendered PKGBUILD $version"

if runuser -u builder -- "$work/src/packaging/linux/aur/render-pkgbuild.sh" --offline hikarisub-stable-bin \
        "${version%%-*}-rc.1" "$tarball" "$work/pre" > /dev/null 2>&1; then
    fail "render-pkgbuild.sh accepted a prerelease for hikarisub-stable-bin"
fi
pass "render-pkgbuild.sh refuses a prerelease for hikarisub-stable-bin"

[ $published = 1 ] || cp "$tarball" "$work/pkg/hikarisub-$version-linux-x86_64.tar.gz"
chown -R builder "$work"
(cd "$work/pkg" && runuser -u builder -- makepkg -s --noconfirm > "$work/makepkg.log" 2>&1) ||
    { cat "$work/makepkg.log" >&2; fail "makepkg"; }
pkgfile=$(ls "$work"/pkg/hikarisub-beta-bin-"$pkgver"-1-x86_64.pkg.tar.* | head -1)
pass "makepkg built ${pkgfile##*/}"

namcap_check() # <file>
{
    local out bad
    out=$(namcap "$1" 2>&1 || true)
    echo "$out"
    bad=$(printf '%s\n' "$out" | grep -E ' (E|W): ' |
        grep -vE "ELF files outside of a valid path \('opt/'\)|Reference to x86_64 should be changed to \\\$CARCH|needed in files \['opt/hikarisub/libhikari_webview\.so'\]" ||
        true)
    if printf '%s\n' "$bad" | grep -q ' E: '; then
        fail "namcap errors on ${1##*/}: $(printf '%s\n' "$bad" | grep ' E: ')"
    fi
    if [ -n "$bad" ]; then
        echo "namcap warnings (reported, not fatal):"
        printf '%s\n' "$bad"
    fi
    pass "namcap ${1##*/}"
}
namcap_check "$work/pkg/PKGBUILD"
namcap_check "$pkgfile"

(cd "$work/pkg" && runuser -u builder -- makepkg --printsrcinfo | diff - .SRCINFO) || fail ".SRCINFO is stale"
pass ".SRCINFO matches"

pacman -U --noconfirm "$pkgfile" > /dev/null
[ "$(cat /opt/hikarisub/package-kind.txt)" = arch ] || fail "package-kind.txt is not arch"
[ "$(readlink /usr/bin/hikarisub)" = /opt/hikarisub/hikarisub ] || fail "/usr/bin/hikarisub"
[ ! -e /opt/hikarisub/libexec/hikarisub-update-helper ] || fail "the AUR package ships the update helper"
[ ! -e /usr/share/polkit-1/actions/io.github.altqx.HikariSub.update.policy ] || fail "the AUR package ships the polkit policy"
[ -f /usr/share/licenses/hikarisub-beta-bin/LICENSE ] || fail "no license"
[ "$(cat /opt/hikarisub/aur-channel.txt)" = beta ] || fail "aur-channel.txt is not beta"
grep -q '^Exec=hikarisub %u$' /usr/share/applications/io.github.altqx.HikariSub.desktop || fail "Exec="
desktop-file-validate /usr/share/applications/io.github.altqx.HikariSub.desktop || fail "desktop-file-validate"
update-desktop-database -q /usr/share/applications
for type in x-scheme-handler/hikarisub text/x-hikarisub-source; do
    [ "$(xdg-mime query default $type)" = io.github.altqx.HikariSub.desktop ] || fail "xdg-mime query default $type"
done
appstreamcli validate --no-net /usr/share/metainfo/io.github.altqx.HikariSub.metainfo.xml || fail "appstreamcli"
grep -q "webkit2gtk-4.1" "$work/pkg/PKGBUILD" || fail "PKGBUILD lacks webkit2gtk-4.1 optdepends"
grep -q "gtk3" "$work/pkg/PKGBUILD" || fail "PKGBUILD lacks gtk3 optdepends"
unresolved=$(find /opt/hikarisub -type f \( -name '*.so*' -o -perm -u+x \) ! -name 'libhikari_webview.so' -print0 | xargs -0 -r ldd 2>/dev/null |
             grep 'not found' | sort -u || true)
[ -z "$unresolved" ] || fail "missing after pacman -U: $unresolved"
pass "pacman -U: markers arch and beta, no helper or policy, every library resolves, desktop files valid, hikarisub:// handler"

home=/home/tester
as_tester() { runuser -u tester -- env HOME=$home "$@"; }
if [ $expect_version = 1 ]; then
    out=$(as_tester timeout 20 /usr/bin/hikarisub --version 2>/tmp/version-stderr.txt) ||
        fail "--version exited $?: $out $(cat /tmp/version-stderr.txt)"
    [[ $out =~ ^${version//./\\.}\ \((arch|AUR)\)$ ]] || fail "--version printed '$out' (stderr: $(cat /tmp/version-stderr.txt))"
    pass "--version: $out"
else
    skip "--version (the build has no --version switch yet)"
fi
as_tester python3 "$src/tests/packaging/check-helpers.py" --dir /opt/hikarisub ||
    fail "aur: helper startup handshake failed"
pass "aur: helpers completed startup handshakes"
trace=/tmp/aur-trace.log
rm -f "$trace"
as_tester env HIKARISUB_PERF_TRACE="$trace" \
    timeout 60 xvfb-run -a -s '-screen 0 1280x1024x24' dbus-run-session -- /usr/bin/hikarisub --quit-after-first-frame \
    > /tmp/aur-gui.log 2>&1 || { cat /tmp/aur-gui.log >&2; fail "the installed app failed to render first frame"; }
grep -q '^process_start ' "$trace" || { cat /tmp/aur-gui.log >&2; fail "aur: missing process_start in trace"; }
grep -q '^first_frame ' "$trace" || { cat /tmp/aur-gui.log >&2; fail "aur: missing first_frame in trace"; }
grep -qx 'webview_backend: disabled' /tmp/aur-gui.log || { cat /tmp/aur-gui.log >&2; fail "aur: expected webview_backend: disabled without WebKitGTK"; }
pass "the installed app rendered first frame (webview_backend: disabled without WebKitGTK)"

pacman -S --noconfirm --needed webkit2gtk-4.1 gtk3 > /dev/null
[ -f /opt/hikarisub/libhikari_webview.so ] || fail "aur: missing /opt/hikarisub/libhikari_webview.so"
unresolved=$(ldd /opt/hikarisub/libhikari_webview.so 2>/dev/null | grep 'not found' || true)
[ -z "$unresolved" ] || fail "aur: unresolved in libhikari_webview.so after installing optdepends: $unresolved"
rm -f "$trace"
as_tester env HIKARISUB_PERF_TRACE="$trace" \
    timeout 60 xvfb-run -a -s '-screen 0 1280x1024x24' dbus-run-session -- /usr/bin/hikarisub --quit-after-first-frame \
    > /tmp/aur-gui-webview.log 2>&1 || { cat /tmp/aur-gui-webview.log >&2; fail "aur: app failed to render first frame with WebKitGTK"; }
grep -qx 'webview_backend: wry-addon' /tmp/aur-gui-webview.log || {
    cat /tmp/aur-gui-webview.log >&2
    fail "aur: expected webview_backend: wry-addon with WebKitGTK installed"
}
pass "the installed app loaded libhikari_webview.so (webview_backend: wry-addon)"

pacman -R --noconfirm hikarisub-beta-bin > /dev/null
[ ! -e /opt/hikarisub ] || fail "/opt/hikarisub is still there"
[ "$(cat $home/.local/share/hikari-test-marker)" = keep ] || fail "\$HOME changed"
pass "pacman -R: /opt/hikarisub gone, \$HOME untouched"
