package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
	"io"
	"os"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/spf13/cobra"
	"golang.org/x/term"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

// Exit codes beyond 1 (any other failure), documented in docs/usage.md.
const (
	exitInvalid    = 2 // the request was invalid; nothing changed
	exitIncomplete = 3 // setup or removal stopped partway; rerun to resume
)

type exitError struct {
	code int
	err  error
}

func (e *exitError) Error() string { return e.err.Error() }
func (e *exitError) Unwrap() error { return e.err }

func invalid(err error) error {
	if err == nil {
		return nil
	}
	return &exitError{exitInvalid, err}
}

func incomplete(rec *runners.Record, err error) error {
	if err == nil || rec == nil {
		return err
	}
	return &exitError{exitIncomplete, fmt.Errorf("%w\nNothing after the failed step ran. Fix the cause and run the same command again to continue, or remove the runner", err)}
}

func printStep(cmd *cobra.Command) runners.Progress {
	return func(s runners.Step) {
		if s.Status != runners.Running {
			fmt.Fprintf(cmd.ErrOrStderr(), "[%s] %s %s\n", s.Status, s.Name, s.Detail)
		}
	}
}

func isTerminal(cmd *cobra.Command) (*os.File, bool) {
	f, ok := cmd.InOrStdin().(*os.File)
	return f, ok && term.IsTerminal(int(f.Fd()))
}

func ask(cmd *cobra.Command, in *bufio.Reader, question, def string) (string, error) {
	if def != "" {
		question += " [" + def + "]"
	}
	fmt.Fprint(cmd.ErrOrStderr(), question+": ")
	line, err := in.ReadString('\n')
	if err != nil {
		return "", errors.New("canceled")
	}
	if line = strings.TrimSpace(line); line == "" {
		return def, nil
	}
	return line, nil
}

func readSecret(cmd *cobra.Command, prompt string, fromStdin bool) (string, error) {
	if fromStdin {
		return readToken(cmd.InOrStdin())
	}
	f, ok := isTerminal(cmd)
	if !ok {
		return "", invalid(errors.New("pipe the token with the matching --…-token-stdin flag or use a terminal"))
	}
	fmt.Fprint(cmd.ErrOrStderr(), prompt+" (hidden): ")
	secret, err := term.ReadPassword(int(f.Fd()))
	fmt.Fprintln(cmd.ErrOrStderr())
	defer clear(secret)
	if err != nil {
		return "", errors.New("could not read token")
	}
	return readToken(strings.NewReader(string(secret)))
}

// accountClient returns a GitHub client for host using the selected or
// default saved account, or GHRUNNER_TOKEN when no account is selected.
func accountClient(ctx context.Context, profile, host string) (*githubapi.Client, error) {
	if token := os.Getenv("GHRUNNER_TOKEN"); profile == "" && token != "" {
		return githubapi.NewForHost(token, host)
	}
	var client *githubapi.Client
	err := withProfiles(ctx, func(p *accounts.Profiles) error {
		id := profile
		if id == "" {
			var err error
			if id, err = p.Default(); err != nil {
				return err
			}
			if id == "" {
				return errors.New("select an account with --account ID, set a default with ghrunner account default ID, or use a registration token")
			}
		}
		list, err := p.List()
		if err != nil {
			return err
		}
		for _, a := range list {
			if a.ID != id {
				continue
			}
			if accountHost := strings.TrimSpace(a.Host); (accountHost == "" && host != "github.com") || (accountHost != "" && accountHost != host) {
				return fmt.Errorf("account %s is for %s, not %s; choose an account for that host", a.Login, map[bool]string{true: "github.com", false: a.Host}[a.Host == ""], host)
			}
			client, err = p.Client(ctx, id)
			return err
		}
		return errors.New("account profile not found")
	})
	return client, err
}

var hostnameChars = regexp.MustCompile(`[^A-Za-z0-9._-]+`)

func defaultRunnerName() string {
	h, _ := os.Hostname()
	h = strings.Trim(hostnameChars.ReplaceAllString(strings.Split(h, ".")[0], "-"), "-._")
	if h == "" {
		h = "runner"
	}
	if len(h) > 40 {
		h = h[:40]
	}
	return h
}

func splitList(s string) []string {
	var out []string
	for _, v := range strings.Split(s, ",") {
		if v = strings.TrimSpace(v); v != "" {
			out = append(out, v)
		}
	}
	return out
}

func runnerAddCommand(profile *string) *cobra.Command {
	var (
		target, name, labels, group, workspace, createUser, existingUser  string
		userProfile, outbound                                             string
		reads, writes                                                     []string
		tokenStdin, ephemeral, disableUpdate, docker, noBoot, dryRun, yes bool
		dockerRootful                                                     bool
	)
	cmd := &cobra.Command{
		Use:   "add",
		Short: "Set up a runner on this computer: dedicated user, workspace, service and GitHub registration",
		Long: `Set up a self-hosted runner on this computer.

Credentials: pass --registration-token-stdin with the token from the target's
"New self-hosted runner" settings page (no account needed), or let the
selected or default saved account request a token (--account ID).
Without --url in a terminal, add asks for each setting.

Exit codes: 0 done, 1 failed, 2 invalid request (nothing changed),
3 stopped partway (run the same command again to continue).`,
		Example: `ghrunner runner add --url https://github.com/OWNER/REPO --labels gpu --yes
echo "$TOKEN" | ghrunner runner add --url https://github.com/ORG --registration-token-stdin --read /srv/data --yes
ghrunner runner add --url https://github.com/OWNER/REPO --dry-run`,
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			ctx := cmd.Context()
			_, terminal := isTerminal(cmd)
			guided := terminal && target == "" && !tokenStdin
			in := bufio.NewReader(cmd.InOrStdin())
			useAccount := !tokenStdin
			if guided {
				var err error
				if target, err = ask(cmd, in, "GitHub repository, organization or enterprise URL", ""); err != nil {
					return err
				}
				choice, err := ask(cmd, in, "Credential: 1 = registration token from GitHub settings, 2 = saved account", "1")
				if err != nil {
					return err
				}
				useAccount = choice == "2"
				if name, err = ask(cmd, in, "Runner name", firstNonEmpty(name, defaultRunnerName())); err != nil {
					return err
				}
				l, err := ask(cmd, in, "Extra labels, comma separated", labels)
				if err != nil {
					return err
				}
				labels = l
				if err := askUserSettings(cmd, in, &createUser, &existingUser, &workspace, &reads, &writes, &docker, &outbound, firstNonEmpty(name, defaultRunnerName())); err != nil {
					return err
				}
			}
			t, err := runners.ParseTarget(target)
			if err != nil {
				return invalid(err)
			}
			req := runners.Request{Target: t, Name: firstNonEmpty(name, defaultRunnerName()), Labels: splitList(labels), Group: group,
				Ephemeral: ephemeral, DisableUpdate: disableUpdate, Workspace: workspace, Docker: docker || dockerRootful, DockerRootful: dockerRootful,
				StartAtBoot: !noBoot, Profile: userProfile, Outbound: strings.TrimPrefix(outbound, "any")}
			switch {
			case existingUser != "" && createUser != "":
				return invalid(errors.New("choose --create-user or --existing-user, not both"))
			case existingUser != "":
				req.User = existingUser
			default:
				req.User, req.CreateUser = firstNonEmpty(createUser, runners.DefaultUser(req.Name)), true
			}
			for _, p := range reads {
				req.Folders = append(req.Folders, runners.FolderGrant{Path: p, Access: runners.ReadOnly})
			}
			for _, p := range writes {
				req.Folders = append(req.Folders, runners.FolderGrant{Path: p, Access: runners.ReadWrite})
			}
			credential := "Registration token from " + t.SettingsURL()
			if useAccount {
				credential = "Saved account; it requests a registration token just before registering (" + githubapi.RequiredPermission(t.Scope) + ")"
			}
			plan, err := runners.Preview(req, credential)
			if err != nil {
				return invalid(err)
			}
			if dryRun || !plan.Supported {
				if !plan.Supported {
					return invalid(errors.New(plan.Reason))
				}
				return output(cmd, plan)
			}
			if guided || (terminal && !yes) {
				for _, item := range plan.Review {
					fmt.Fprintf(cmd.ErrOrStderr(), "%-24s %s\n", item.Title, item.Detail)
					if item.Risk != "" {
						fmt.Fprintf(cmd.ErrOrStderr(), "%-24s ! %s\n", "", item.Risk)
					}
				}
				if answer, err := ask(cmd, in, "Apply these changes? yes/no", "no"); err != nil || !strings.HasPrefix(strings.ToLower(answer), "y") {
					return errors.New("nothing was changed")
				}
			} else if !yes {
				return invalid(errors.New("pass --yes to apply without a terminal, or --dry-run to review"))
			}
			// Asked for only when registration is still pending, so resuming a
			// registered runner needs no credential at all.
			source := func(ctx context.Context) (string, error) {
				if useAccount {
					client, err := accountClient(ctx, *profile, t.Host)
					if err != nil {
						return "", err
					}
					return runners.AccountToken(client, t, false)(ctx)
				}
				if guided || !tokenStdin {
					fmt.Fprintf(cmd.ErrOrStderr(), "Open %s, choose this OS, and copy the value after --token.\n", t.SettingsURL())
				}
				return readSecret(cmd, "Registration token", tokenStdin)
			}
			rec, err := runners.Add(ctx, req, source, printStep(cmd))
			if err != nil {
				return incomplete(rec, err)
			}
			return output(cmd, rec)
		},
	}
	f := cmd.Flags()
	f.StringVar(&target, "url", "", "Repository, organization or enterprise URL, e.g. https://github.com/OWNER/REPO")
	f.BoolVar(&tokenStdin, "registration-token-stdin", false, "Read the registration token from standard input instead of using an account")
	f.StringVar(&name, "name", "", "Runner name (default: this computer's name)")
	f.StringVar(&labels, "labels", "", "Extra labels, comma separated; built-in labels are always kept")
	f.StringVar(&group, "group", "", "Runner group (organization or enterprise only)")
	f.StringVar(&workspace, "workspace", "", "Work folder outside any home folder (default: under "+runners.Base+"/work)")
	f.StringVar(&createUser, "create-user", "", "Name of the new non-admin user that runs jobs (default: ghr-NAME)")
	f.StringVar(&existingUser, "existing-user", "", "Run jobs as this existing non-admin user instead")
	f.StringArrayVar(&reads, "read", nil, "Give the runner read access to this folder (repeatable)")
	f.StringArrayVar(&writes, "write", nil, "Give the runner read and write access to this folder (repeatable)")
	f.StringVar(&userProfile, "profile", runners.Restricted, "restricted: no login, SSH or sudo, sandboxed service, rootless Docker only; standard: none of these limits")
	f.BoolVar(&docker, "docker", false, "Let jobs use Docker: rootless Docker running as the runner user (Linux)")
	f.BoolVar(&dockerRootful, "docker-rootful", false, "Add the user to the docker group instead (administrator-equivalent; needs --profile standard)")
	f.StringVar(&outbound, "outbound", "any", "any, or web: only DNS, HTTP and HTTPS leave this computer as the runner user (Linux)")
	f.BoolVar(&ephemeral, "ephemeral", false, "Take one job, then unregister")
	f.BoolVar(&disableUpdate, "disable-update", false, "Turn off the runner's automatic updates")
	f.BoolVar(&noBoot, "no-start-at-boot", false, "Do not start the service when the computer starts")
	f.BoolVar(&dryRun, "dry-run", false, "Show every change without requesting a token or changing anything")
	f.BoolVarP(&yes, "yes", "y", false, "Apply without asking")
	return cmd
}

// askUserSettings is the guided part of add for the runner user and its access.
func askUserSettings(cmd *cobra.Command, in *bufio.Reader, createUser, existingUser, workspace *string, reads, writes *[]string, docker *bool, outbound *string, name string) error {
	choice, err := ask(cmd, in, "Runner user: 1 = create a dedicated restricted user, 2 = reuse an existing restricted user", "1")
	if err != nil {
		return err
	}
	if choice == "2" {
		if *existingUser, err = ask(cmd, in, "Existing user name", *existingUser); err != nil {
			return err
		}
	} else if *createUser, err = ask(cmd, in, "New user name", firstNonEmpty(*createUser, runners.DefaultUser(name))); err != nil {
		return err
	}
	if *workspace, err = ask(cmd, in, "Work folder (empty for the default under "+runners.Base+"/work)", *workspace); err != nil {
		return err
	}
	r, err := ask(cmd, in, "Folders the runner may read, comma separated", strings.Join(*reads, ","))
	if err != nil {
		return err
	}
	w, err := ask(cmd, in, "Folders the runner may read and change, comma separated", strings.Join(*writes, ","))
	if err != nil {
		return err
	}
	*reads, *writes = splitList(r), splitList(w)
	d, err := ask(cmd, in, "Docker for jobs: no, or rootless", map[bool]string{true: "rootless", false: "no"}[*docker])
	if err != nil {
		return err
	}
	*docker = strings.HasPrefix(strings.ToLower(d), "r")
	*outbound, err = ask(cmd, in, "Outbound network: any, or web (DNS, HTTP and HTTPS only; Linux)", *outbound)
	return err
}

func firstNonEmpty(values ...string) string {
	for _, v := range values {
		if v != "" {
			return v
		}
	}
	return ""
}

func runnerLifecycleCommands(profile *string) []*cobra.Command {
	control := func(action, short string) *cobra.Command {
		var force, dry bool
		c := &cobra.Command{Use: action + " NAME", Short: short, Args: cobra.ExactArgs(1),
			RunE: func(cmd *cobra.Command, args []string) error {
				if dry {
					return review(cmd, func() ([]runners.ReviewItem, error) { return runners.PlanControl(args[0], action) })
				}
				if err := runners.ControlRunner(cmd.Context(), args[0], action, force); err != nil {
					return err
				}
				return output(cmd, map[string]string{"runner": args[0], "action": action, "result": "done"})
			}}
		if action == "stop" || action == "restart" {
			c.Flags().BoolVar(&force, "force", false, "Act even if a job is running or its state is unknown; a running job is cancelled")
		}
		c.Flags().BoolVar(&dry, "dry-run", false, "Show what would change, and whether a job is running, without changing anything")
		return c
	}
	var lines int
	logs := &cobra.Command{Use: "logs NAME", Short: "Show recent service and runner diagnostics with secrets removed", Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			text, err := runners.RunnerLogs(cmd.Context(), args[0], lines)
			if err != nil {
				return err
			}
			_, err = io.WriteString(cmd.OutOrStdout(), text+"\n")
			return err
		}}
	logs.Flags().IntVar(&lines, "lines", 200, "Lines per log (at most 2000)")

	var withGitHub bool
	list := &cobra.Command{Use: "list", Short: "List runners set up on this computer with service and GitHub state", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			items, err := runners.Inventory()
			if err != nil {
				return err
			}
			if withGitHub {
				for i := range items {
					t := items[i].Record.Request.Target
					ctx, cancel := context.WithTimeout(cmd.Context(), 30*time.Second)
					client, err := accountClient(ctx, *profile, t.Host)
					if err == nil {
						items[i].GitHub, err = runners.FindRemote(ctx, client, t, items[i].Record.Request.Name)
					}
					cancel()
					if err != nil {
						items[i].Problem = strings.TrimSpace(items[i].Problem + " GitHub: " + err.Error())
					}
				}
			}
			return output(cmd, items)
		}}
	list.Flags().BoolVar(&withGitHub, "github", false, "Also read online, offline and busy state from GitHub with an account")

	var repairForce, repairDry bool
	repair := &cobra.Command{Use: "repair NAME", Short: "Reinstall the service and reapply folder, Docker, login and outbound settings", Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			if repairDry {
				return review(cmd, func() ([]runners.ReviewItem, error) { return runners.PlanRepair(args[0]) })
			}
			rec, err := runners.RepairRunner(cmd.Context(), args[0], repairForce, printStep(cmd))
			if err != nil {
				return incomplete(rec, err)
			}
			return output(cmd, rec)
		}}

	repair.Flags().BoolVar(&repairForce, "force", false, "Repair even if a job is running or its state is unknown; a running job is cancelled")
	repair.Flags().BoolVar(&repairDry, "dry-run", false, "Show what would be reapplied without changing anything")

	var updateVersion string
	var updateForce, updateDry bool
	update := &cobra.Command{Use: "update NAME", Short: "Install another official runner version beside the current one and switch to it",
		Long: `Download and verify an official actions/runner release, stop the service, switch
bin and externals to it and start again. The replaced version is kept for
rollback. --version takes an exact version, "latest", or nothing for the
version this app pins. Versions other than the pinned one are verified
against the SHA-256 published in their release notes.`,
		Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			if updateDry {
				return review(cmd, func() ([]runners.ReviewItem, error) {
					return runners.PlanUpdate(cmd.Context(), args[0], updateVersion, false)
				})
			}
			version := updateVersion
			if version == "latest" {
				v, err := runnerpkg.Latest(cmd.Context())
				if err != nil {
					return err
				}
				version = v
			}
			rec, err := runners.UpdateRunnerVersion(cmd.Context(), args[0], version, updateForce, printStep(cmd))
			if err != nil {
				return err
			}
			return output(cmd, rec)
		}}
	update.Flags().StringVar(&updateVersion, "version", "", `Exact version such as 2.338.2, or "latest"; default: the pinned version`)
	update.Flags().BoolVar(&updateForce, "force", false, "Update even if a job is running or its state is unknown; a running job is cancelled")
	update.Flags().BoolVar(&updateDry, "dry-run", false, "Show the versions, verification and effects without changing anything")

	var rollbackForce, rollbackDry bool
	rollback := &cobra.Command{Use: "rollback NAME", Short: "Switch back to the runner version the last update replaced", Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			if rollbackDry {
				return review(cmd, func() ([]runners.ReviewItem, error) { return runners.PlanUpdate(cmd.Context(), args[0], "", true) })
			}
			rec, err := runners.RollbackRunnerVersion(cmd.Context(), args[0], rollbackForce, printStep(cmd))
			if err != nil {
				return err
			}
			return output(cmd, rec)
		}}
	rollback.Flags().BoolVar(&rollbackForce, "force", false, "Roll back even if a job is running or its state is unknown; a running job is cancelled")
	rollback.Flags().BoolVar(&rollbackDry, "dry-run", false, "Show the switch without changing anything")

	var opts runners.RemoveOptions
	var removalStdin, yes, removeDry bool
	remove := &cobra.Command{Use: "remove NAME", Short: "Uninstall the service and files; optionally unregister, delete the workspace or the user",
		Long: `Remove a runner from this computer. Each choice is separate:
  (default)           stop and uninstall the service, revoke folder and Docker access, delete runner files
  --unregister        also remove it from GitHub (removal token or account)
  --delete-workspace  also delete the work folder, if setup created it
  --delete-user       also delete the runner user, if setup created it
To only stop or keep it from starting at boot, use stop or disable.
To remove a runner from GitHub when this computer is gone, use delete-remote.`,
		Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			rec, err := runners.LoadRecord(args[0])
			if err != nil {
				return invalid(err)
			}
			if removeDry {
				return review(cmd, func() ([]runners.ReviewItem, error) { return runners.PlanRemoval(args[0], opts) })
			}
			if _, terminal := isTerminal(cmd); !yes && !(terminal && confirm(cmd, "Remove runner "+args[0]+"?")) {
				return invalid(errors.New("pass --yes to remove without a terminal; nothing was changed"))
			}
			var source runners.TokenSource
			if opts.Unregister {
				if removalStdin || os.Getenv("GHRUNNER_TOKEN") == "" && *profile == "" && !hasDefaultAccount(cmd.Context()) {
					t := rec.Request.Target
					if !removalStdin {
						fmt.Fprintf(cmd.ErrOrStderr(), "Open %s, choose Remove on the runner, and copy its removal token.\n", t.URL()+"/settings/actions/runners")
					}
					token, err := readSecret(cmd, "Removal token", removalStdin)
					if err != nil {
						return err
					}
					source = runners.StaticToken(token)
				} else {
					client, err := accountClient(cmd.Context(), *profile, rec.Request.Target.Host)
					if err != nil {
						return err
					}
					source = runners.AccountToken(client, rec.Request.Target, true)
				}
			}
			rec, err = runners.Uninstall(cmd.Context(), args[0], opts, source, printStep(cmd))
			if err != nil {
				return incomplete(rec, err)
			}
			return output(cmd, rec)
		}}
	rf := remove.Flags()
	rf.BoolVar(&opts.Unregister, "unregister", false, "Also remove the runner from GitHub")
	rf.BoolVar(&removalStdin, "removal-token-stdin", false, "Read the removal token from standard input instead of using an account")
	rf.BoolVar(&opts.DeleteWorkspace, "delete-workspace", false, "Also delete the work folder if setup created it")
	rf.BoolVar(&opts.DeleteUser, "delete-user", false, "Also delete the runner user if setup created it")
	rf.BoolVar(&opts.Force, "force", false, "Remove even if a job is running; the job is cancelled")
	rf.BoolVarP(&yes, "yes", "y", false, "Remove without asking")
	rf.BoolVar(&removeDry, "dry-run", false, "Show what would be removed or kept, without changing anything or requesting a token")

	deps := &cobra.Command{Use: "deps", Short: "Install libraries the runner needs from the system's package sources", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			text, err := runners.InstallDependencies(cmd.Context())
			if err != nil {
				return err
			}
			return output(cmd, map[string]string{"result": firstNonEmpty(text, "All runner libraries are present")})
		}}

	labels := &cobra.Command{Use: "labels SCOPE TARGET RUNNER_ID [LABEL...]", Short: "Replace a runner's custom labels on GitHub; built-in labels stay",
		Args: cobra.MinimumNArgs(3), RunE: func(cmd *cobra.Command, args []string) error {
			return withRemote(cmd, *profile, args[0], args[1], func(ctx context.Context, c *githubapi.Client) (any, error) {
				return c.SetLabels(ctx, args[0], args[1], args[2], args[3:])
			})
		}}
	deleteRemote := &cobra.Command{Use: "delete-remote SCOPE TARGET RUNNER_ID", Short: "Remove a runner from GitHub, e.g. when its computer is gone",
		Args: cobra.ExactArgs(3), RunE: func(cmd *cobra.Command, args []string) error {
			return withRemote(cmd, *profile, args[0], args[1], func(ctx context.Context, c *githubapi.Client) (any, error) {
				return map[string]string{"deleted": args[2]}, c.DeleteRunner(ctx, args[0], args[1], args[2])
			})
		}}
	var runs int
	jobs := &cobra.Command{Use: "jobs OWNER/REPO RUNNER_NAME", Short: "Show recent jobs a runner ran in a repository",
		Args: cobra.ExactArgs(2), RunE: func(cmd *cobra.Command, args []string) error {
			return withRemote(cmd, *profile, "repo", args[0], func(ctx context.Context, c *githubapi.Client) (any, error) {
				return c.RunnerJobs(ctx, args[0], args[1], runs)
			})
		}}
	jobs.Flags().IntVar(&runs, "runs", 10, "How many recent workflow runs to scan (at most 50)")
	return []*cobra.Command{runnerAddCommand(profile), list, control("start", "Start the runner service"), control("stop", "Stop the runner service"),
		control("restart", "Restart the runner service"), control("enable", "Start the runner when the computer starts"),
		control("disable", "Do not start the runner when the computer starts"), logs, repair, update, rollback, remove, deps, labels, deleteRemote, jobs}
}

// review prints a dry-run plan; invalid requests exit with code 2.
func review(cmd *cobra.Command, plan func() ([]runners.ReviewItem, error)) error {
	items, err := plan()
	if err != nil {
		return invalid(err)
	}
	return output(cmd, map[string]any{"dry_run": true, "review": items})
}

func confirm(cmd *cobra.Command, question string) bool {
	answer, err := ask(cmd, bufio.NewReader(cmd.InOrStdin()), question+" yes/no", "no")
	return err == nil && strings.HasPrefix(strings.ToLower(answer), "y")
}

func hasDefaultAccount(ctx context.Context) bool {
	found := false
	_ = withProfiles(ctx, func(p *accounts.Profiles) error {
		id, err := p.Default()
		found = err == nil && id != ""
		return nil
	})
	return found
}

// withRemote runs a GitHub-only action with an account for github.com, or the
// host given by GHRUNNER_HOST for GitHub Enterprise Server.
func withRemote(cmd *cobra.Command, profile, scope, target string, action func(context.Context, *githubapi.Client) (any, error)) error {
	if _, err := githubapi.RunnerEndpoint(scope, target); err != nil {
		return invalid(err)
	}
	ctx, cancel := context.WithTimeout(cmd.Context(), 60*time.Second)
	defer cancel()
	client, err := accountClient(ctx, profile, firstNonEmpty(os.Getenv("GHRUNNER_HOST"), "github.com"))
	if err != nil {
		return err
	}
	result, err := action(ctx, client)
	if err != nil {
		return err
	}
	return output(cmd, result)
}

func groupMembershipCommands(profile *string) []*cobra.Command {
	member := func(use, short string, add bool) *cobra.Command {
		return &cobra.Command{Use: use + " SCOPE TARGET GROUP_ID RUNNER_ID", Short: short, Args: cobra.ExactArgs(4),
			RunE: func(cmd *cobra.Command, args []string) error {
				group, err1 := strconv.ParseInt(args[2], 10, 64)
				runner, err2 := strconv.ParseInt(args[3], 10, 64)
				if err := errors.Join(err1, err2); err != nil {
					return invalid(errors.New("GROUP_ID and RUNNER_ID are numbers; see ghrunner groups list and ghrunner runners"))
				}
				return withRemote(cmd, *profile, args[0], args[1], func(ctx context.Context, c *githubapi.Client) (any, error) {
					return map[string]any{"group": group, "runner": runner, "member": add}, c.SetGroupMembership(ctx, args[0], args[1], group, runner, add)
				})
			}}
	}
	repo := func(use, short string, allow bool) *cobra.Command {
		return &cobra.Command{Use: use + " ORG GROUP_ID OWNER/REPO", Short: short, Args: cobra.ExactArgs(3),
			RunE: func(cmd *cobra.Command, args []string) error {
				group, err := strconv.ParseInt(args[1], 10, 64)
				if err != nil {
					return invalid(errors.New("GROUP_ID is a number; see ghrunner groups list"))
				}
				return withRemote(cmd, *profile, "org", args[0], func(ctx context.Context, c *githubapi.Client) (any, error) {
					return map[string]any{"group": group, "repository": args[2], "allowed": allow}, c.SetGroupRepository(ctx, args[0], group, args[2], allow)
				})
			}}
	}
	return []*cobra.Command{
		member("add-runner", "Move a runner into a runner group", true),
		member("remove-runner", "Return a runner to the default group", false),
		repo("allow-repo", "Let a repository use a group with selected-repository access", true),
		repo("deny-repo", "Stop a repository from using a group", false),
	}
}

func helperCommand() *cobra.Command {
	var socket string
	cmd := &cobra.Command{Use: "helper", Hidden: true, Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error { return runners.Serve(cmd.Context(), socket) }}
	cmd.Flags().StringVar(&socket, "socket", "", "")
	return cmd
}
