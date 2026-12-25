//go:build desktop && production

package main

import (
	"context"
	"embed"
	"fmt"
	"io/fs"
	"log"
	"os"
	"runtime"
	"slices"
	"time"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/events"

	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/desktopbackend"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

//go:embed branding/icon-256.png
var icon []byte

//go:embed ui/dist
var frontend embed.FS

// backgroundArg starts the app without opening its window, as at login.
const backgroundArg = "--background"

var background bool

func main() {
	if len(os.Args) == 2 && os.Args[1] == "--version" {
		fmt.Println(buildinfo.Version)
		return
	}
	if len(os.Args) > 1 && os.Args[1] == "--system-update" {
		if len(os.Args) != 6 { // a sudo rule may allow this with any arguments: never open the window as root
			log.Fatal("invalid system update request")
		}
		if err := appupdate.RunSystemUpdate(context.Background(), buildinfo.Version, os.Args[2], "desktop", os.Args[3], os.Args[4], os.Args[5]); err != nil {
			log.Fatal(err)
		}
		return
	}
	// The privileged runner helper: started by Call through pkexec or the macOS
	// administrator prompt, it serves one typed request and exits.
	if len(os.Args) == 4 && os.Args[1] == "--runner-helper" && os.Args[2] == "--socket" {
		if err := runners.Serve(context.Background(), os.Args[3]); err != nil {
			log.Fatal(err)
		}
		return
	}
	runners.HelperCommand = func(exe, socket string) []string { return []string{exe, "--runner-helper", "--socket", socket} }
	if len(os.Args) == 2 && os.Args[1] == "--remote" { // another computer's app, over its SSH session
		if err := desktopbackend.ServeRemote(context.Background(), "desktop", os.Stdin, os.Stdout); err != nil {
			log.Fatal(err)
		}
		return
	}
	background = slices.Contains(os.Args[1:], backgroundArg)
	appupdate.WaitForReplaced(os.Args[1:])
	if err := launch(); err != nil {
		log.Fatal(err)
	}
}

func setup(middleware application.Middleware) (*application.App, *application.WebviewWindow, error) {
	assets, err := fs.Sub(frontend, "ui/dist")
	if err != nil {
		return nil, nil, err
	}
	var app *application.App
	var window *application.WebviewWindow
	var single *application.SingleInstanceOptions
	// macOS itself opens the running app again. The smoke build sets middleware and must run by itself.
	if runtime.GOOS != "darwin" && middleware == nil {
		exe, _ := os.Executable() // now: once an update replaces the file, Linux reports it as deleted
		single = &application.SingleInstanceOptions{
			UniqueID:       "io.github.soykot360.GitHubRunnerManager",
			AdditionalData: map[string]string{"version": buildinfo.Version},
			OnSecondInstanceLaunch: func(second application.SecondInstanceData) {
				if window == nil || slices.Contains(second.Args, backgroundArg) {
					return
				}
				show(window)
				if version := second.AdditionalData["version"]; version != "" && version != buildinfo.Version {
					offerRestart(app, window, exe, version)
				}
			},
		}
	}
	app = application.New(application.Options{
		Name: "GitHub Runner Manager",
		Icon: icon,
		Assets: application.AssetOptions{
			Handler:    application.BundledAssetFileServer(assets),
			Middleware: middleware,
		},
		SingleInstance: single,
	})
	const width, height = 1120, 760
	window = app.Window.NewWithOptions(application.WebviewWindowOptions{
		Title: "GitHub Runner Manager",
		Linux: application.LinuxWindow{Icon: icon},
		URL:   "/",
		Width: width, Height: height, MinWidth: 600, MinHeight: 400,
		Hidden: background,
	})
	problems := keepRunning(app, window)
	if background { // without an icon nothing would show that it runs; at sign-in the icon can come late
		app.Event.OnApplicationEvent(events.Common.ApplicationStarted, func(*application.ApplicationEvent) {
			time.AfterFunc(time.Minute, func() {
				if !trayShown() && !window.IsVisible() {
					window.Show()
					window.Minimise()
				}
			})
		})
	}
	fitScreen(app, window, width, height)
	if runtime.GOOS == "darwin" {
		menu := app.NewMenu()
		menu.AddRole(application.AppMenu)
		menu.AddRole(application.EditMenu)
		menu.AddRole(application.WindowMenu)
		menu.AddSubmenu("Help").Add("Check for Updates").OnClick(func(*application.Context) {
			window.EmitEvent("application:update-check")
		})
		app.Menu.Set(menu)
	}

	console := desktopbackend.WithKeyChooser(desktopbackend.WithEmitter(desktopbackend.New(func(restore bool, kind string) (string, error) {
		file, filter := "profiles.grmbackup", "*.grmbackup"
		if kind == "runner state" {
			file, filter = "runner-state.grmstate", "*.grmstate;*.json" // .json: version 1 backups
		}
		if restore {
			return app.Dialog.OpenFile().AttachToWindow(window).
				SetTitle("Open a "+kind+" backup").
				AddFilter("Runner Manager backup", filter).PromptForSingleSelection()
		}
		return app.Dialog.SaveFile().AttachToWindow(window).
			SetMessage("Save an encrypted "+kind+" backup").SetFilename(file).
			AddFilter("Runner Manager backup", filter).PromptForSingleSelection()
	}, func(download bool) (string, error) {
		dialog := app.Dialog.OpenFile().AttachToWindow(window)
		if download {
			return dialog.SetTitle("Choose where to save the application update").
				CanChooseFiles(false).CanChooseDirectories(true).PromptForSingleSelection()
		}
		return dialog.SetTitle("Choose a downloaded application package").
			CanChooseFiles(true).CanChooseDirectories(false).PromptForSingleSelection()
	}), func(name string, data any) { app.Event.Emit(name, data) }), func() (string, error) {
		return app.Dialog.OpenFile().AttachToWindow(window).SetTitle("Choose the GitHub App private key").
			AddFilter("Private key", "*.pem").CanChooseFiles(true).CanChooseDirectories(false).PromptForSingleSelection()
	})
	desktopbackend.WithLogin(console, app.Autostart.IsEnabled, func(on bool) error {
		if !on {
			return app.Autostart.Disable()
		}
		return app.Autostart.EnableWithOptions(application.AutostartOptions{Arguments: []string{backgroundArg}})
	})
	app.RegisterService(application.NewService(console))
	if middleware == nil {
		watchRunners(app, window, console, problems)
	}
	return app, window, nil
}
