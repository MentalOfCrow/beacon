#!/usr/bin/env bash
# Build Beacon for Linux x86_64 and package it. Writes into dist/:
#
#   beacon-<v>-linux-x86_64.tar.gz   a folder to unpack anywhere: bin/beacon,
#                                    share/applications, share/icons, share/doc.
#                                    This is what Beacon's own updater installs.
#   beacon_<v>_amd64.deb             for Debian, Ubuntu and their kin (into /usr)
#   beacon-<v>-1.x86_64.rpm          for Fedora, openSUSE and their kin (into /usr)
#   SHA256SUMS-linux.txt             the SHA-256 of each, which the updater checks
#
# Options: --skip-build (package target/release/beacon as it is),
#          --no-deb, --no-rpm.
# Needs: tar, gzip, sha256sum; dpkg-deb for the .deb, rpmbuild for the .rpm.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

build=1 deb=1 rpm=1
for arg in "$@"; do
    case "$arg" in
        --skip-build) build=0 ;;
        --no-deb) deb=0 ;;
        --no-rpm) rpm=0 ;;
        *) echo "package-linux.sh: unknown option $arg" >&2; exit 2 ;;
    esac
done

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
[[ -n "$version" ]] || { echo "no version in Cargo.toml" >&2; exit 1; }
if (( build )); then
    cargo build --release --locked -p beacon-app
fi
exe=target/release/beacon
[[ -x "$exe" ]] || { echo "no $exe" >&2; exit 1; }

dist="$root/dist"
mkdir -p "$dist"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The tree under a prefix, shared by all three packages.
stage() { # <prefix dir>
    local p="$1"
    install -Dm755 "$exe" "$p/bin/beacon"
    install -Dm644 installer/linux/beacon.desktop "$p/share/applications/beacon.desktop"
    install -Dm644 installer/linux/beacon-settings.desktop "$p/share/applications/beacon-settings.desktop"
    install -Dm644 assets/icon/beacon-32.png "$p/share/icons/hicolor/32x32/apps/beacon.png"
    install -Dm644 assets/icon/beacon-256.png "$p/share/icons/hicolor/256x256/apps/beacon.png"
    install -Dm644 LICENSE "$p/share/doc/beacon/LICENSE"
    install -Dm644 THIRD-PARTY-NOTICES.md "$p/share/doc/beacon/THIRD-PARTY-NOTICES.md"
    install -Dm644 README.md "$p/share/doc/beacon/README.md"
    install -Dm644 config.example.toml "$p/share/doc/beacon/config.example.toml"
}

name="beacon-$version-linux-x86_64"
stage "$work/$name"
tar -C "$work" --sort=name --owner=0 --group=0 --numeric-owner -czf "$dist/$name.tar.gz" "$name"
files=("$name.tar.gz")

if (( deb )); then
    d="$work/deb"
    stage "$d/usr"
    mkdir -p "$d/DEBIAN"
    size="$(du -sk "$d/usr" | cut -f1)"
    cat > "$d/DEBIAN/control" <<CONTROL
Package: beacon
Version: $version
Section: x11
Priority: optional
Architecture: amd64
Maintainer: Beacon <https://github.com/ulaas/beacon>
Installed-Size: $size
Depends: libc6 (>= 2.35), libxkbcommon0
Recommends: libvulkan1, libwayland-client0, libxkbcommon-x11-0
Homepage: https://ulaas.github.io/beacon/
Description: Terminal with sessions, agent workspaces and shader effects
 Beacon is a terminal built on libghostty, with tabs and split panes,
 shells kept running in sessions when the window closes, a workspace for
 coding agents in git worktrees of their own, and shader effects.
CONTROL
    file="beacon_${version}_amd64.deb"
    dpkg-deb --root-owner-group --build "$d" "$dist/$file" >/dev/null
    files+=("$file")
fi

if (( rpm )); then
    r="$work/rpm"
    mkdir -p "$r"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
    stage "$r/tree/usr"
    cat > "$r/SPECS/beacon.spec" <<SPEC
Name:           beacon
Version:        $version
Release:        1
Summary:        Terminal with sessions, agent workspaces and shader effects
License:        MIT
URL:            https://ulaas.github.io/beacon/
BuildArch:      x86_64
AutoReqProv:    yes
Recommends:     vulkan-loader

%description
Beacon is a terminal built on libghostty, with tabs and split panes,
shells kept running in sessions when the window closes, a workspace for
coding agents in git worktrees of their own, and shader effects.

%install
mkdir -p %{buildroot}
cp -a $r/tree/usr %{buildroot}/usr

%files
%license /usr/share/doc/beacon/LICENSE
%doc /usr/share/doc/beacon/README.md
%doc /usr/share/doc/beacon/THIRD-PARTY-NOTICES.md
%doc /usr/share/doc/beacon/config.example.toml
/usr/bin/beacon
/usr/share/applications/beacon.desktop
/usr/share/applications/beacon-settings.desktop
/usr/share/icons/hicolor/32x32/apps/beacon.png
/usr/share/icons/hicolor/256x256/apps/beacon.png
SPEC
    rpmbuild --quiet --define "_topdir $r" --define "_build_id_links none" -bb "$r/SPECS/beacon.spec"
    file="beacon-$version-1.x86_64.rpm"
    cp "$r/RPMS/x86_64/$file" "$dist/$file"
    files+=("$file")
fi

(cd "$dist" && sha256sum -- "${files[@]}" > SHA256SUMS-linux.txt)
cat "$dist/SHA256SUMS-linux.txt"
