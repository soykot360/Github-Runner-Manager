//go:build desktop && production && !linux

package main

func trayShown() bool { return true }
