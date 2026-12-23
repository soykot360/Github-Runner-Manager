package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"runtime"
	"time"

	"github.com/spf13/cobra"
	"golang.org/x/term"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

func main() {
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt)
	defer cancel()
	var err error
	if len(os.Args) == 6 && os.Args[1] == "--system-update" {
		err = appupdate.RunSystemUpdate(ctx, buildinfo.Version, os.Args[2], "cli", os.Args[3], os.Args[4], os.Args[5])
	} else {
		err = command().ExecuteContext(ctx)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		var coded *exitError
		if errors.As(err, &coded) {
			os.Exit(coded.code)
		}
		os.Exit(1)
	}
}

func command() *cobra.Command {
	root := &cobra.Command{
		Use:           "ghrunner",
		Short:         "GitHub Actions Runner Manager (development preview)",
		SilenceUsage:  true,
		SilenceErrors: true,
	}
	root.SetFlagErrorFunc(func(_ *cobra.Command, err error) error { return invalid(err) })
	var profile string
	root.PersistentFlags().StringVar(&profile, "account", "", "Look up GitHub resources using the given account profile ID")
	root.AddCommand(
		auditCommand(),
		toolchainCommand(),
		accessCommand(),
		&cobra.Command{Use: "version", Short: "Print the application version", Args: cobra.NoArgs, RunE: func(cmd *cobra.Command, _ []string) error {
			_, err := fmt.Fprintln(cmd.OutOrStdout(), buildinfo.Version)
			return err
		}},
		&cobra.Command{Use: "doctor", Short: "Report this computer's OS, architecture and the tools runners use (git, Docker, service manager)", Args: cobra.NoArgs, RunE: doctor},
		setupCommand(),
		managerCommand(),
		accountCommand(&profile),
		preflightCommand(),
		monitorCommand(&profile),
		workflowCommand(&profile),
		fleetCommand(&profile),
		discoveryCommand("repos", "List repositories the account can see", (*githubapi.Client).Repositories, &profile),
		discoveryCommand("orgs", "List organizations the account belongs to", (*githubapi.Client).Organizations, &profile),
		runnerCommand(&profile),
		groupsCommand(&profile),
		databaseCommand(),
		backupCommand(),
		updateCommand(),
		helperCommand(),
		remoteCommand(),
		&cobra.Command{
			Use:   "runners SCOPE TARGET",
			Short: "List repository or organization runners",
			Args:  cobra.ExactArgs(2),
			RunE: func(cmd *cobra.Command, args []string) error {
				endpoint, err := githubapi.RunnerEndpoint(args[0], args[1])
				if err != nil {
					return err
				}
				return discover(cmd, profile, endpoint, true)
			},
		},
	)
	finish(root)
	return root
}

func runnerCommand(profile *string) *cobra.Command {
	runner := &cobra.Command{Use: "runner", Short: "Set up, operate and remove self-hosted runners"}
	runner.AddCommand(runnerLifecycleCommands(profile)...)
	pkg := &cobra.Command{Use: "package", Short: "Work with official GitHub Actions runner packages"}
	pkg.AddCommand(
		packageCommand("download", "Download and verify the pinned runner archive for this platform", runnerpkg.Download),
		packageCommand("stage", "Prepare a private directory from the verified runner archive", runnerpkg.Stage),
	)
	runner.AddCommand(pkg, &cobra.Command{
		Use:   "inspect SCOPE TARGET RUNNER_ID",
		Short: "Read a runner's status and labels from GitHub",
		Args:  cobra.ExactArgs(3),
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx, cancel := context.WithTimeout(cmd.Context(), 30*time.Second)
			defer cancel()
			client, err := githubClient(ctx, *profile)
			if err != nil {
				return err
			}
			details, err := client.InspectRunner(ctx, args[0], args[1], args[2])
			if err != nil {
				return err
			}
			return output(cmd, details)
		},
	})
	return runner
}

func databaseCommand() *cobra.Command {
	database := &cobra.Command{Use: "database", Short: "Manage encrypted local application state"}
	database.AddCommand(&cobra.Command{
		Use: "check", Short: "Check SQLCipher page authentication and SQLite structure", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			if err := withProfiles(cmd.Context(), (*accounts.Profiles).CheckState); err != nil {
				return err
			}
			return output(cmd, map[string]string{"integrity": "ok"})
		},
	})
	return database
}

func groupsCommand(selected *string) *cobra.Command {
	group := &cobra.Command{Use: "groups", Short: "List runner groups and manage their runners and repositories"}
	group.AddCommand(&cobra.Command{
		Use:   "list SCOPE TARGET",
		Short: "List runner groups in an organization",
		Args:  cobra.ExactArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			ctx, cancel := context.WithTimeout(cmd.Context(), 30*time.Second)
			defer cancel()
			client, err := githubClient(ctx, *selected)
			if err != nil {
				return err
			}
			groups, err := client.RunnerGroups(ctx, args[0], args[1])
			if err != nil {
				return err
			}
			return output(cmd, groups)
		},
	})
	group.AddCommand(groupMembershipCommands(selected)...)
	return group
}

func packageCommand(name, short string, action func(context.Context, string, string, string) (string, error)) *cobra.Command {
	return &cobra.Command{
		Use:   name + " DIRECTORY",
		Short: short,
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			if args[0] == "" {
				return errors.New("an existing destination directory is required")
			}
			path, err := action(cmd.Context(), args[0], runtime.GOOS, runtime.GOARCH)
			if err != nil {
				return err
			}
			return output(cmd, map[string]string{"path": path, "runner_version": runnerpkg.Version})
		},
	}
}

func doctor(cmd *cobra.Command, _ []string) error {
	report := map[string]any{"os": runtime.GOOS, "arch": runtime.GOARCH}
	for _, name := range []string{"git", "docker", "systemctl", "launchctl", "sc.exe"} {
		_, err := exec.LookPath(name)
		report[name] = err == nil
	}
	return output(cmd, report)
}

func accountCommand(selected *string) *cobra.Command {
	account := &cobra.Command{Use: "account", Short: "Manage local GitHub account profiles"}
	account.AddCommand(
		browserAccountCommand(),
		addTokenCommand(),
		addAppCommand(),
		appInstallationsCommand(),
		rotateAppKeyCommand(),
		withShort(tokenCommand("rotate ID", cobra.ExactArgs(1), func(cmd *cobra.Command, p *accounts.Profiles, token string, args []string) error {
			return p.Rotate(cmd.Context(), args[0], token)
		}), "Replace an account's token with a new one for the same GitHub identity"),
		&cobra.Command{Use: "gh-sessions", Short: "List accounts already signed in to GitHub CLI", Args: cobra.NoArgs,
			RunE: func(cmd *cobra.Command, _ []string) error {
				items, err := accounts.CLISessions(cmd.Context())
				if err != nil {
					return err
				}
				return output(cmd, items)
			}},
		&cobra.Command{Use: "connect-gh LOGIN", Short: "Connect a github.com GitHub CLI session without saving a token copy",
			Example: "ghrunner account connect-gh octocat", Args: cobra.ExactArgs(1),
			RunE: func(cmd *cobra.Command, args []string) error {
				ctx, cancel := context.WithTimeout(cmd.Context(), 45*time.Second)
				defer cancel()
				return withProfiles(ctx, func(p *accounts.Profiles) error {
					account, err := p.AddCLI(ctx, args[0])
					if err != nil {
						return err
					}
					return output(cmd, account)
				})
			}},

		&cobra.Command{Use: "rename ID NAME", Short: "Set the local display name for an account", Args: cobra.ExactArgs(2),
			RunE: func(cmd *cobra.Command, args []string) error {
				return withProfiles(cmd.Context(), func(p *accounts.Profiles) error { return p.Rename(args[0], args[1]) })
			}},
		&cobra.Command{Use: "default [ID]", Short: "Set the default account, or clear it when no ID is supplied", Args: cobra.MaximumNArgs(1),
			RunE: func(cmd *cobra.Command, args []string) error {
				id := ""
				if len(args) == 1 {
					id = args[0]
				}
				return withProfiles(cmd.Context(), func(p *accounts.Profiles) error { return p.SetDefault(id) })
			}},

		&cobra.Command{Use: "list", Short: "List saved accounts", Args: cobra.NoArgs, RunE: func(cmd *cobra.Command, _ []string) error {
			return withProfiles(cmd.Context(), func(p *accounts.Profiles) error {
				profiles, err := p.List()
				if err != nil {
					return err
				}
				return output(cmd, profiles)
			})
		}},
		&cobra.Command{Use: "remove ID", Short: "Remove a saved account and its vault credential", Args: cobra.ExactArgs(1), RunE: func(cmd *cobra.Command, args []string) error {
			return withProfiles(cmd.Context(), func(p *accounts.Profiles) error {
				return p.Remove(args[0])
			})
		}},
		&cobra.Command{
			Use: "check-access SCOPE [OWNER [REPOSITORY]]", Args: cobra.RangeArgs(1, 3),
			Short: "Probe identity and read-only GitHub access without changing any runner",
			RunE: func(cmd *cobra.Command, args []string) error {
				var owner, repo string
				switch {
				case args[0] == "identity" && len(args) == 1:
				case args[0] == "repo" && len(args) == 3:
					owner, repo = args[1], args[2]
				case args[0] == "org" && len(args) == 2:
					owner = args[1]
				default:
					return errors.New("use identity, repo OWNER REPOSITORY, or org ORGANIZATION")
				}
				ctx, cancel := context.WithTimeout(cmd.Context(), 45*time.Second)
				defer cancel()
				client, err := githubClient(ctx, *selected)
				if err != nil {
					return err
				}
				report, err := client.ValidateAccess(ctx, args[0], owner, repo)
				if err != nil {
					return err
				}
				return output(cmd, report)
			},
		},
		&cobra.Command{Use: "verify", Short: "Check that the selected account still works and show who it acts as", Args: cobra.NoArgs, RunE: func(cmd *cobra.Command, _ []string) error {
			ctx, cancel := context.WithTimeout(cmd.Context(), 30*time.Second)
			defer cancel()
			client, err := githubClient(ctx, *selected)
			if err != nil {
				return err
			}
			user, err := client.Self(ctx)
			if err != nil {
				return err
			}
			return output(cmd, user)
		}},
	)
	return account
}

func withShort(c *cobra.Command, short string) *cobra.Command { c.Short = short; return c }

func tokenCommand(use string, args cobra.PositionalArgs, action func(*cobra.Command, *accounts.Profiles, string, []string) error) *cobra.Command {
	var fromStdin bool
	cmd := &cobra.Command{
		Use:  use,
		Args: args,
		RunE: func(cmd *cobra.Command, args []string) error {
			token, err := promptToken(cmd, fromStdin)
			if err != nil {
				return err
			}
			return withProfiles(cmd.Context(), func(p *accounts.Profiles) error {
				return action(cmd, p, token, args)
			})
		},
	}
	cmd.Flags().BoolVar(&fromStdin, "token-stdin", false, "Read one token from a pipe or redirected standard input")
	return cmd
}

func promptToken(cmd *cobra.Command, fromStdin bool) (string, error) {
	input := cmd.InOrStdin()
	file, isFile := input.(*os.File)
	terminal := isFile && term.IsTerminal(int(file.Fd()))
	if !terminal && fromStdin {
		return readToken(input)
	}
	if !terminal {
		return "", errors.New("use a terminal or pass --token-stdin with redirected input")
	}
	fmt.Fprint(cmd.ErrOrStderr(), "GitHub token: ")
	secret, err := term.ReadPassword(int(file.Fd()))
	fmt.Fprintln(cmd.ErrOrStderr())
	if err != nil {
		return "", errors.New("could not read token")
	}
	defer clear(secret)
	return readToken(bytes.NewReader(secret))
}

func readToken(input io.Reader) (string, error) {
	const maxTokenBytes = 2560
	data, err := io.ReadAll(io.LimitReader(input, maxTokenBytes+3))
	if err != nil {
		return "", errors.New("could not read token")
	}
	defer clear(data)
	token := bytes.TrimSuffix(bytes.TrimSuffix(data, []byte("\n")), []byte("\r"))
	if len(token) == 0 || len(token) > maxTokenBytes || bytes.IndexFunc(token, func(r rune) bool {
		return r <= ' ' || r > '~'
	}) != -1 {
		return "", errors.New("expected one nonempty GitHub token")
	}
	return string(token), nil
}

func withProfiles(ctx context.Context, action func(*accounts.Profiles) error) error {
	p, err := accounts.Open(ctx)
	if err != nil {
		return err
	}
	defer p.Close()
	return action(p)
}

func githubClient(ctx context.Context, profile string) (*githubapi.Client, error) {
	if token := os.Getenv("GHRUNNER_TOKEN"); profile == "" && token != "" {
		return githubapi.New(token)
	}
	p, err := accounts.Open(ctx)
	if err != nil {
		return nil, err
	}
	defer p.Close()
	if profile == "" {
		profile, err = p.Default()
		if err != nil {
			return nil, err
		}
		if profile == "" {
			return nil, errors.New("select an account with --account ID or set one with ghrunner account default ID")
		}
	}
	return p.Client(ctx, profile)
}

func discoveryCommand(use, short string, list func(*githubapi.Client, context.Context) ([]json.RawMessage, error), selected *string) *cobra.Command {
	return &cobra.Command{
		Use:   use,
		Short: short,
		Args:  cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			ctx, cancel := context.WithTimeout(cmd.Context(), 30*time.Second)
			defer cancel()
			client, err := githubClient(ctx, *selected)
			if err != nil {
				return err
			}
			items, err := list(client, ctx)
			if err != nil {
				return err
			}
			return output(cmd, items)
		},
	}
}

func discover(cmd *cobra.Command, profile, endpoint string, runners bool) error {
	ctx, cancel := context.WithTimeout(cmd.Context(), 30*time.Second)
	defer cancel()
	client, err := githubClient(ctx, profile)
	if err != nil {
		return err
	}
	items, err := client.List(ctx, endpoint, runners)
	if err != nil {
		return err
	}
	return output(cmd, items)
}

func output(cmd *cobra.Command, v any) error {
	enc := json.NewEncoder(cmd.OutOrStdout())
	enc.SetIndent("", "  ")
	return enc.Encode(v)
}
