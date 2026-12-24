//go:build desktop && production

package main

import "github.com/godbus/dbus/v5"

// trayShown reports whether this desktop shows tray icons; GNOME without the
// AppIndicator extension, as on Fedora, does not.
func trayShown() bool {
	bus, err := dbus.SessionBus()
	if err != nil {
		return false
	}
	var shown bool
	err = bus.BusObject().Call("org.freedesktop.DBus.NameHasOwner", 0, "org.kde.StatusNotifierWatcher").Store(&shown)
	return err == nil && shown
}
