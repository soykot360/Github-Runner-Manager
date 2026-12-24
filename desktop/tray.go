//go:build desktop && production

package main

import (
	_ "embed"
	"runtime"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/events"
)

//go:embed branding/tray-template.png
var trayTemplate []byte // black on clear: macOS draws it in the menu bar's colour

func show(window *application.WebviewWindow) {
	window.Show()
	window.UnMinimise()
	window.Focus()
}

// keepRunning puts the app in the menu bar or notification area: closing the
// window only hides it, and Quit there (or Cmd+Q) ends the app.
func keepRunning(app *application.App, window *application.WebviewWindow) {
	menu := app.NewMenu()
	menu.Add("Open GitHub Runner Manager").OnClick(func(*application.Context) { show(window) })
	menu.AddSeparator()
	menu.Add("Quit GitHub Runner Manager").OnClick(func(*application.Context) { app.Quit() })
	tray := app.SystemTray.New()
	tray.SetTooltip("GitHub Runner Manager")
	tray.SetMenu(menu)
	if runtime.GOOS == "darwin" {
		tray.SetTemplateIcon(trayTemplate) // a click opens the menu, as others there do
	} else {
		tray.SetIcon(icon)
		tray.OnClick(func() { show(window) })
	}
	window.RegisterHook(events.Common.WindowClosing, func(event *application.WindowEvent) {
		if !trayShown() {
			return // nothing would be left to open or quit it with
		}
		event.Cancel()
		window.Hide()
	})
}

// fitScreen shrinks the first window to a screen smaller than its default size.
func fitScreen(app *application.App, window *application.WebviewWindow, width, height int) {
	app.Event.OnApplicationEvent(events.Common.ApplicationStarted, func(*application.ApplicationEvent) {
		screen := app.Screen.GetPrimary()
		if screen == nil || screen.WorkArea.Width <= 0 || screen.WorkArea.Height <= 0 {
			return
		}
		const frame = 48 // the title bar and borders
		if w, h := min(width, screen.WorkArea.Width), min(height, screen.WorkArea.Height-frame); w < width || h < height {
			window.SetSize(w, h)
			window.Center()
		}
	})
}
