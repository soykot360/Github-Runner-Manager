package main

import (
	"errors"
	"strconv"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
)

func updateCommand() *cobra.Command {
	command := &cobra.Command{Use: "update", Short: "Check, verify and install GitHub Runner Manager application updates"}
	var channel string
	command.PersistentFlags().StringVar(&channel, "channel", "", "Override the configured stable or beta channel")
	for _, sub := range []struct {
		use, short string
		args       cobra.PositionalArgs
	}{
		{"check", "Check for a newer authenticated application release", cobra.NoArgs},
		{"install", "Download, verify and install the newest release over this one", cobra.NoArgs},
		{"download DIRECTORY", "Download and verify the compatible CLI package", cobra.ExactArgs(1)},
		{"verify FILE", "Verify a local file against its signed release", cobra.ExactArgs(1)},
	} {
		command.AddCommand(&cobra.Command{Use: sub.use, Short: sub.short, Args: sub.args,
			RunE: func(cmd *cobra.Command, args []string) error {
				ctx := cmd.Context()
				selected := channel
				if selected == "" {
					prefs, err := appupdate.ReadPreferences(ctx)
					if err != nil {
						return err
					}
					selected = prefs.Channel
				}
				if cmd.Name() == "verify" {
					result, err := appupdate.VerifyPackage(ctx, buildinfo.Version, selected, "cli", args[0])
					if err != nil {
						return err
					}
					return output(cmd, result)
				}
				result, err := appupdate.Check(ctx, buildinfo.Version, selected, "cli")
				if err != nil {
					return err
				}
				if cmd.Name() == "download" {
					result, err = appupdate.Download(ctx, result, args[0])
				} else if cmd.Name() == "install" && result.Status == "available" {
					result, err = appupdate.Install(ctx, result, "cli")
				}
				if err != nil {
					return err
				}
				return output(cmd, result)
			}})
	}
	preferences := &cobra.Command{Use: "preferences", Short: "Show update preferences", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			result, err := appupdate.ReadPreferences(cmd.Context())
			if err != nil {
				return err
			}
			return output(cmd, result)
		}}
	preferences.AddCommand(&cobra.Command{Use: "set CHANNEL HOURS", Short: "Save a release channel and desktop check interval", Args: cobra.ExactArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			hours, err := strconv.Atoi(args[1])
			if err != nil {
				return errors.New("interval must be 0, 6 or 24 hours")
			}
			return appupdate.SetPreferences(cmd.Context(), appupdate.Preferences{Channel: args[0], Hours: hours})
		}})
	command.AddCommand(preferences)
	return command
}
