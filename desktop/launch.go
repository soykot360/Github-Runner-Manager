//go:build desktop && production && !desktopsmoke

package main

func launch() error {
	app, _, err := setup(nil)
	if err != nil {
		return err
	}
	return app.Run()
}
