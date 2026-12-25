//go:build desktop && production && windows

package main

import (
	"github.com/wailsapp/wails/v3/pkg/application"

	"github.com/soykot360/Github-Runner-Manager/internal/winnotify"
)

// The notification service of Wails needs a library here whose licence the project does not allow.
func newNotifier(*application.App, *application.WebviewWindow) func(title, body string) error {
	return winnotify.Show
}
