package appupdate

import (
	"context"
	"runtime"

	"golang.org/x/sys/windows"
)

func compatibleHost(_ context.Context) bool {
	info := windows.RtlGetVersion()
	if runtime.GOARCH == "arm64" {
		return info.MajorVersion >= 10 && info.BuildNumber >= 22000
	}
	return info.MajorVersion >= 10
}
