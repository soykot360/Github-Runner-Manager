//go:build desktop && production && desktopsmoke

package main

import (
	"errors"
	"net/http"
	"sync"
	"sync/atomic"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/events"
)

func launch() error {
	var observed atomic.Bool
	var state sync.Once
	var quit func()
	app, window, err := setup(func(fallback http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if r.Method != http.MethodPost || r.URL.Path != "/__desktop-smoke-ready" {
				fallback.ServeHTTP(w, r)
				return
			}
			w.WriteHeader(http.StatusNoContent)
			state.Do(func() {
				observed.Store(true)
				go quit()
			})
		})
	})
	if err != nil {
		return err
	}
	quit = app.Quit
	window.OnWindowEvent(events.Common.WindowRuntimeReady, func(_ *application.WindowEvent) {
		window.ExecJS(`
			(() => {
				const probe = setInterval(() => {
					// The app opens on this computer's runners; the account list proves the database and vault.
					if (document.querySelector("main h1")?.textContent === "Runners") {
						[...document.querySelectorAll("nav button")].find((b) => b.textContent.trim() === "Accounts")?.click();
					}
					if (document.querySelector("main h1")?.textContent === "Accounts" &&
						document.querySelector("main .empty")?.textContent === "No GitHub accounts are connected." &&
						!document.querySelector("main [role=alert]:not(:empty)")) {
						clearInterval(probe);
						fetch("/__desktop-smoke-ready", { method: "POST" });
					}
				}, 125);
			})()
		`)
	})
	timer := time.AfterFunc(30*time.Second, func() {
		state.Do(app.Quit)
	})
	defer timer.Stop()
	if err := app.Run(); err != nil {
		return err
	}
	if !observed.Load() {
		return errors.New("desktop smoke did not render the accounts view after database and vault initialization")
	}
	return nil
}
