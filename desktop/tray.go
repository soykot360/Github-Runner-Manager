//go:build desktop && production

package main

import (
	_ "embed"
	"fmt"
	"log"
	"runtime"
	"sync"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/desktopbackend"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/events"
	"github.com/wailsapp/wails/v3/pkg/services/notifications"
)

//go:embed branding/tray-template.png
var trayTemplate []byte // black on clear: macOS draws it in the menu bar's colour

func show(window *application.WebviewWindow) {
	window.Show()
	window.UnMinimise()
	window.Focus()
}

// keepRunning puts the app in the menu bar or notification area: closing the
// window only hides it, and Quit there (or Cmd+Q) ends the app. The returned
// function shows the runners' problems there.
func keepRunning(app *application.App, window *application.WebviewWindow) func([]runners.Check) {
	menu := app.NewMenu()
	state := menu.Add(trayState(nil)).SetEnabled(false)
	menu.AddSeparator()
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
	shown := trayState(nil)
	return func(problems []runners.Check) {
		text := trayState(problems)
		if text == shown {
			return
		}
		shown = text
		application.InvokeSync(func() { state.SetLabel(text) })
		tray.SetTooltip("GitHub Runner Manager: " + text)
	}
}

func trayState(problems []runners.Check) string {
	switch len(problems) {
	case 0:
		return "No problems found"
	case 1:
		return problems[0].Name + ": " + problems[0].Detail
	}
	return fmt.Sprintf("%d problems; see Health and backup", len(problems))
}

// watchRunners checks this computer's runners every minute, also while the
// window is hidden, and tells about new problems.
func watchRunners(app *application.App, window *application.WebviewWindow, console *desktopbackend.Console, problems func([]runners.Check)) {
	// Not registered as a service: a desktop without notifications would then keep the app from starting.
	notifier := notifications.New()
	notifier.OnNotificationResponse(func(notifications.NotificationResult) { application.InvokeSync(func() { show(window) }) })
	ready := sync.OnceValue(func() bool {
		if err := notifier.ServiceStartup(app.Context(), application.ServiceOptions{}); err != nil {
			log.Print("notifications are not available: ", err)
			return false
		}
		allowed, err := notifier.RequestNotificationAuthorization()
		return err == nil && allowed
	})
	app.Event.OnApplicationEvent(events.Common.ApplicationStarted, func(*application.ApplicationEvent) {
		go desktopbackend.Watch(app.Context(), console, time.Minute, problems, func(problem runners.Check) {
			if !ready() {
				return
			}
			if err := notifier.SendNotification(notifications.NotificationOptions{ID: problem.Name + " " + problem.Detail, Title: problem.Name, Body: problem.Detail}); err != nil {
				log.Print("could not show a notification: ", err)
			}
		})
	})
}

// offerRestart asks before it switches to a version installed while this one kept
// running, because quitting ends whatever is still going on in the window.
func offerRestart(app *application.App, window *application.WebviewWindow, exe, version string) {
	dialog := app.Dialog.Question().SetTitle("GitHub Runner Manager").AttachToWindow(window).
		SetMessage("Version " + version + " is installed, but " + buildinfo.Version + " is still running. Restart now? Wait for anything in progress to finish first.")
	dialog.AddButton("Yes").SetAsDefault().OnClick(func() {
		if err := appupdate.Relaunch(exe); err != nil {
			app.Dialog.Error().SetTitle("GitHub Runner Manager").AttachToWindow(window).
				SetMessage("The new version did not start. Quit the app from its icon, then open it again.").Show()
			return
		}
		app.Quit()
	})
	dialog.AddButton("No").SetAsCancel()
	dialog.Show()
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
