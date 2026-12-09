#!/bin/sh
# Install, smoke-test and remove a built package inside a clean container
# (CI runs it in ubuntu:24.04 for the .deb and fedora for the .rpm).
#   scripts/test-linux-package.sh dist/openperiph_0.1.0_amd64.deb
# Run as root. Fails if a dependency is missing, a file is not installed,
# a binary does not start, or anything of the package is left after removal.
set -eu

pkg="$1"
case "$pkg" in
    *.deb) kind=deb ;;
    *.rpm) kind=rpm ;;
    *) echo "not a .deb or .rpm: $pkg" >&2; exit 2 ;;
esac

files="
/usr/bin/openperiphd
/usr/bin/openperiph-ui
/usr/bin/openperiph
/usr/lib/udev/rules.d/70-openperiph.rules
/usr/lib/modules-load.d/openperiph.conf
/usr/lib/systemd/user/openperiphd.service
/usr/share/applications/openperiph.desktop
/usr/share/icons/hicolor/scalable/apps/openperiph.svg
/usr/share/licenses/openperiph/LICENSE-MIT
/usr/share/licenses/openperiph/LICENSE-APACHE
/usr/share/licenses/openperiph/LICENSE-Inter.txt
/usr/share/licenses/openperiph/LICENSE-Lucide.txt
"

echo "== install $pkg"
if [ $kind = deb ]; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    # apt resolves the package's Depends from the archive.
    apt-get install -y -qq "./${pkg#./}"
    dpkg -s openperiph | grep -E '^(Version|Depends|Recommends):'
else
    # useradd and su for the run step (the minimal image may lack them).
    dnf install -y -q shadow-utils util-linux
    dnf install -y -q "$pkg"
    rpm -qi openperiph | grep -E '^(Version|Release)'
    rpm -qR openperiph
fi

echo "== files"
for f in $files; do
    [ -e "$f" ] || { echo "missing: $f" >&2; exit 1; }
done
[ -x /usr/bin/openperiphd ] && [ -x /usr/bin/openperiph-ui ] && [ -x /usr/bin/openperiph ]

echo "== shared libraries"
# Nothing the binaries link may be missing once the package's Depends are in.
for b in openperiphd openperiph-ui openperiph; do
    ldd "/usr/bin/$b"
    if ldd "/usr/bin/$b" | grep -q "not found"; then
        echo "$b: missing library" >&2
        exit 1
    fi
done

echo "== udev rules"
if command -v udevadm >/dev/null 2>&1 && udevadm verify --help >/dev/null 2>&1; then
    udevadm verify /usr/lib/udev/rules.d/70-openperiph.rules
fi

echo "== run"
# As a normal user, in a fresh home: the service starts, scans (no devices
# here) and keeps running until stopped; the CLI scans in-process.
useradd -m optest 2>/dev/null || true
su optest -s /bin/sh -c 'openperiph --local scan' || { echo "openperiph scan failed" >&2; exit 1; }
set +e
su optest -s /bin/sh -c 'timeout 5 openperiphd'
code=$?
set -e
# 124: still running when timeout stopped it, which is what a service does.
if [ $code -ne 124 ]; then
    echo "openperiphd exited with $code before the timeout" >&2
    cat /home/optest/.local/share/OpenPeriph/logs/* 2>/dev/null || true
    exit 1
fi

echo "== remove"
if [ $kind = deb ]; then
    apt-get purge -y -qq openperiph
    ! dpkg -s openperiph >/dev/null 2>&1
else
    dnf remove -y -q openperiph
    ! rpm -q openperiph >/dev/null 2>&1
fi
for f in $files; do
    [ ! -e "$f" ] || { echo "left behind: $f" >&2; exit 1; }
done
[ ! -e /usr/share/licenses/openperiph ] || { echo "left behind: /usr/share/licenses/openperiph" >&2; exit 1; }

echo "OK: $pkg installs, runs and removes cleanly"
