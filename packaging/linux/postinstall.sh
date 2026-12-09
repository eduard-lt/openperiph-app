#!/bin/sh
# OpenPeriph post-install (.deb and .rpm): apply the udev rules to devices
# already plugged in and load i2c-dev now, so nothing waits for a reboot.
# Each step may fail harmlessly (containers, chroots, no udev): never fail
# the install over it.

if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules >/dev/null 2>&1 || :
fi
if command -v modprobe >/dev/null 2>&1; then
    modprobe i2c-dev >/dev/null 2>&1 || :
fi
if command -v udevadm >/dev/null 2>&1; then
    udevadm trigger --subsystem-match=hidraw --subsystem-match=i2c-dev >/dev/null 2>&1 || :
fi
if command -v systemctl >/dev/null 2>&1; then
    systemctl --global daemon-reload >/dev/null 2>&1 || :
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t /usr/share/icons/hicolor >/dev/null 2>&1 || :
fi
echo "To start the OpenPeriph service at login: systemctl --user enable --now openperiphd"
exit 0
