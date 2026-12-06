package main

import (
	"errors"
	"fmt"
	"io"
	"os"
	"strings"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
)

func addTokenCommand() *cobra.Command {
	var host string
	cmd := tokenCommand("add", cobra.NoArgs, func(cmd *cobra.Command, p *accounts.Profiles, token string, _ []string) error {
		profile, err := p.AddForHost(cmd.Context(), host, token)
		if err != nil {
			return err
		}
		return output(cmd, profile)
	})
	cmd.Short = "Save a personal access token for github.com or a GitHub Enterprise host"
	cmd.Flags().StringVar(&host, "host", "github.com", "GitHub host: github.com, a GitHub Enterprise Server hostname, or SUBDOMAIN.ghe.com")
	return cmd
}

type appFlags struct {
	host    string
	appID   int64
	keyFile string
}

func (f *appFlags) bind(cmd *cobra.Command) {
	cmd.Flags().StringVar(&f.host, "host", "github.com", "GitHub host the App belongs to")
	cmd.Flags().Int64Var(&f.appID, "app-id", 0, "GitHub App ID, from the App's settings page")
	cmd.Flags().StringVar(&f.keyFile, "key-file", "", "Path to the App's private key (.pem); its contents go to the OS vault, the file is not kept")
	_ = cmd.MarkFlagRequired("app-id")
	_ = cmd.MarkFlagRequired("key-file")
}

// readKey reads a private key file without following it into huge or special files.
func readKey(path string) ([]byte, error) {
	info, err := os.Stat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() || info.Size() > 16<<10 {
		return nil, errors.New("--key-file must be the App's .pem file")
	}
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	return io.ReadAll(io.LimitReader(f, 16<<10))
}

func appInstallationsCommand() *cobra.Command {
	var f appFlags
	cmd := &cobra.Command{
		Use: "app-installations", Short: "List where a GitHub App is installed, to choose one for add-app", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			key, err := readKey(f.keyFile)
			if err != nil {
				return err
			}
			defer clear(key)
			info, installs, err := accounts.AppInstallations(cmd.Context(), f.host, f.appID, key)
			if err != nil {
				return err
			}
			return output(cmd, map[string]any{"app": info, "installations": installs})
		},
	}
	f.bind(cmd)
	return cmd
}

func addAppCommand() *cobra.Command {
	var f appFlags
	var installation int64
	cmd := &cobra.Command{
		Use: "add-app", Short: "Save a GitHub App installation as an account; it requests short-lived tokens itself",
		Example: "ghrunner account add-app --app-id 123456 --key-file ~/Downloads/app.private-key.pem --installation 7890",
		Args:    cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			key, err := readKey(f.keyFile)
			if err != nil {
				return err
			}
			defer clear(key)
			if installation == 0 {
				_, installs, err := accounts.AppInstallations(cmd.Context(), f.host, f.appID, key)
				if err != nil {
					return err
				}
				if len(installs) != 1 {
					var where []string
					for _, i := range installs {
						where = append(where, fmt.Sprintf("%d (%s)", i.ID, i.Account.Login))
					}
					return fmt.Errorf("the App is installed in %d places; pass --installation: %s", len(installs), strings.Join(where, ", "))
				}
				installation = installs[0].ID
			}
			return withProfiles(cmd.Context(), func(p *accounts.Profiles) error {
				profile, err := p.AddApp(cmd.Context(), f.host, f.appID, key, installation)
				if err != nil {
					return err
				}
				return output(cmd, profile)
			})
		},
	}
	f.bind(cmd)
	cmd.Flags().Int64Var(&installation, "installation", 0, "Installation ID; optional when the App is installed in one place")
	return cmd
}

func rotateAppKeyCommand() *cobra.Command {
	var keyFile string
	cmd := &cobra.Command{
		Use: "rotate-app-key ID", Short: "Replace a GitHub App account's private key after GitHub accepts the new one", Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			key, err := readKey(keyFile)
			if err != nil {
				return err
			}
			defer clear(key)
			return withProfiles(cmd.Context(), func(p *accounts.Profiles) error { return p.RotateAppKey(cmd.Context(), args[0], key) })
		},
	}
	cmd.Flags().StringVar(&keyFile, "key-file", "", "Path to the new private key (.pem)")
	_ = cmd.MarkFlagRequired("key-file")
	return cmd
}
