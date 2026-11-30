//go:build desktop && production

package main

import (
	"embed"
	"fmt"
	"io/fs"
	"log"
	"os"

	"github.com/wailsapp/wails/v3/pkg/application"

	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/desktopbackend"
)

//go:embed branding/icon-256.png
var icon []byte

//go:embed ui/dist
var frontend embed.FS

func main() {
	if len(os.Args) == 2 && os.Args[1] == "--version" {
		fmt.Println(buildinfo.Version)
		return
	}
	if err := launch(); err != nil {
		log.Fatal(err)
	}
}

func setup(middleware application.Middleware) (*application.App, *application.WebviewWindow, error) {
	assets, err := fs.Sub(frontend, "ui/dist")
	if err != nil {
		return nil, nil, err
	}
	app := application.New(application.Options{
		Name: "GitHub Runner Manager",
		Icon: icon,
		Assets: application.AssetOptions{
			Handler:    application.BundledAssetFileServer(assets),
			Middleware: middleware,
		},
		Mac: application.MacOptions{ApplicationShouldTerminateAfterLastWindowClosed: true},
	})
	window := app.Window.NewWithOptions(application.WebviewWindowOptions{
		Title: "GitHub Runner Manager",
		Linux: application.LinuxWindow{Icon: icon},
		URL:   "/",
		Width: 1120, Height: 760, MinWidth: 760, MinHeight: 520,
	})
	app.RegisterService(application.NewService(desktopbackend.New(func() (string, error) {
		return app.Dialog.OpenFile().
			AttachToWindow(window).
			SetTitle("Choose where to save the runner archive").
			CanChooseFiles(false).
			CanChooseDirectories(true).
			PromptForSingleSelection()
	}, func(restore bool) (string, error) {
		if restore {
			return app.Dialog.OpenFile().AttachToWindow(window).
				SetTitle("Open an encrypted profile backup").
				AddFilter("Runner Manager backup", "*.grmbackup").PromptForSingleSelection()
		}
		return app.Dialog.SaveFile().AttachToWindow(window).
			SetMessage("Save an encrypted profile backup").SetFilename("profiles.grmbackup").
			AddFilter("Runner Manager backup", "*.grmbackup").PromptForSingleSelection()
	})))
	return app, window, nil
}
