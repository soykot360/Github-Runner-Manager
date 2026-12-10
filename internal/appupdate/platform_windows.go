package appupdate

import (
	"context"
	"errors"
	"runtime"

	"golang.org/x/sys/windows"
)

func ubuntuRelease() string { return "" }

func compatibleHost(_ context.Context) bool {
	info := windows.RtlGetVersion()
	if runtime.GOARCH == "arm64" {
		return info.MajorVersion >= 10 && info.BuildNumber >= 22000
	}
	return info.MajorVersion >= 10
}

// heldOpen reports a file another process has open without delete sharing.
func heldOpen(err error) bool {
	return errors.Is(err, windows.ERROR_SHARING_VIOLATION) || errors.Is(err, windows.ERROR_LOCK_VIOLATION)
}
