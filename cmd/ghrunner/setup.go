package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"time"

	"github.com/spf13/cobra"
	"golang.org/x/term"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
)

func setupCommand() *cobra.Command {
	return &cobra.Command{
		Use: "setup", Short: "Check encrypted local storage and guide the first account connection", Args: cobra.NoArgs,
		Example: "ghrunner setup\nghrunner account connect-gh github.com octocat",
		RunE: func(cmd *cobra.Command, _ []string) error {
			input, terminal := cmd.InOrStdin().(*os.File)
			if !terminal || !term.IsTerminal(int(input.Fd())) {
				return errors.New("setup requires an interactive terminal. Use account connect-gh or account add --token-stdin for automation")
			}
			ctx := cmd.Context()
			if err := withProfiles(ctx, (*accounts.Profiles).CheckState); err != nil {
				return err
			}
			fmt.Fprintln(cmd.ErrOrStderr(), "Encrypted local storage is ready.")
			sessions, _ := accounts.CLISessions(ctx)
			for _, session := range sessions {
				if !session.Active || session.State != "success" || session.Host != "github.com" {
					continue
				}
				fmt.Fprintf(cmd.ErrOrStderr(), "Use your active GitHub CLI session, %s on %s? [Y/n] ", session.Login, session.Host)
				answer, err := bufio.NewReader(input).ReadString('\n')
				if err != nil {
					return errors.New("setup canceled before account authorization")
				}
				if value := strings.ToLower(strings.TrimSpace(answer)); value == "" || value == "y" || value == "yes" {
					return withProfiles(ctx, func(p *accounts.Profiles) error {
						account, err := p.AddCLI(ctx, session.Host, session.Login)
						if err != nil {
							return err
						}
						return output(cmd, account)
					})
				}
				break
			}
			fmt.Fprintln(cmd.ErrOrStderr(), "Enter a personal access token, or press Ctrl+C to leave setup. Run account gh-sessions to see more hosts.")
			token, err := promptToken(cmd, false)
			if err != nil {
				return err
			}
			return withProfiles(ctx, func(p *accounts.Profiles) error {
				verify, cancel := context.WithTimeout(ctx, 30*time.Second)
				defer cancel()
				account, err := p.Add(verify, token)
				if err != nil {
					return err
				}
				return output(cmd, account)
			})
		},
	}
}
