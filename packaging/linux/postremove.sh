#!/bin/sh
# OpenPeriph post-remove (.deb and .rpm): drop the access the udev rules gave.
# User data (~/.config/OpenPeriph, ~/.local/share/OpenPeriph) is left alone,
# as on Windows. Never fails the removal.

if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules >/dev/null 2>&1 || :
    udevadm trigger --subsystem-match=hidraw --subsystem-match=i2c-dev >/dev/null 2>&1 || :
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t /usr/share/icons/hicolor >/dev/null 2>&1 || :
fi
exit 0
