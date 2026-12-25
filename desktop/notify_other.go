//go:build desktop && production && !windows

package main

import (
	"log"
	"sync"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/services/notifications"
)

// newNotifier returns a function that shows a notification; choosing one opens the window.
func newNotifier(app *application.App, window *application.WebviewWindow) func(title, body string) error {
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
	return func(title, body string) error {
		if !ready() {
			return nil
		}
		return notifier.SendNotification(notifications.NotificationOptions{ID: title + " " + body, Title: title, Body: body})
	}
}
