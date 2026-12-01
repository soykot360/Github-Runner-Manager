package main

import (
	"fmt"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
)

func browserAccountCommand() *cobra.Command {
	var privateRepos bool
	cmd := &cobra.Command{
		Use: "connect-browser", Short: "Authorize using the project GitHub OAuth App",
		Args: cobra.NoArgs, Hidden: !accounts.DeviceConfigured(),
		Example: "ghrunner account connect-browser",
		RunE: func(cmd *cobra.Command, _ []string) error {
			ctx := cmd.Context()
			session, err := accounts.StartDevice(ctx, privateRepos)
			if err != nil {
				return err
			}
			fmt.Fprintf(cmd.ErrOrStderr(), "Open https://github.com/login/device and enter %s. Press Ctrl+C to cancel.\n", session.Prompt.UserCode)
			token, err := session.Wait(ctx)
			if err != nil {
				return err
			}
			return withProfiles(ctx, func(p *accounts.Profiles) error {
				account, err := p.Add(ctx, token)
				if err != nil {
					return err
				}
				return output(cmd, account)
			})
		},
	}
	cmd.Flags().BoolVar(&privateRepos, "private-repos", false, "Request GitHub's broad repo scope for private repository access")
	return cmd
}
