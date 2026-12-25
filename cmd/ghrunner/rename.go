package main

import (
	"bufio"
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

// credentials are what a change that registers and removes runners needs: an
// account, or the two one-hour tokens from GitHub.
type credentials struct {
	client                *githubapi.Client
	registration, removal string
}

func (c credentials) source(t runners.Target, removal bool) runners.TokenSource {
	if c.client != nil {
		return runners.AccountToken(c.client, t, removal)
	}
	if removal {
		return runners.StaticToken(c.removal)
	}
	return runners.StaticToken(c.registration)
}

func readCredentials(cmd *cobra.Command, profile string, t runners.Target, registration, removal, fromStdin bool) (c credentials, err error) {
	if !registration && !removal {
		return c, nil
	}
	if fromStdin {
		in := bufio.NewReader(cmd.InOrStdin())
		for _, want := range []struct {
			needed bool
			into   *string
		}{{registration, &c.registration}, {removal, &c.removal}} {
			if !want.needed {
				continue
			}
			line, _ := in.ReadString('\n')
			if *want.into, err = readToken(strings.NewReader(line)); err != nil {
				return c, invalid(fmt.Errorf("--tokens-stdin reads the tokens this change needs, one per line, the registration token first: %w", err))
			}
		}
		return c, nil
	}
	if _, terminal := isTerminal(cmd); !terminal || os.Getenv("GHRUNNER_TOKEN") != "" || profile != "" || hasDefaultAccount(cmd.Context()) {
		c.client, err = accountClient(cmd.Context(), profile, t.Host)
		return c, err
	}
	if registration {
		fmt.Fprintf(cmd.ErrOrStderr(), "Open %s, choose this OS, and copy the value after --token.\n", t.SettingsURL())
		if c.registration, err = readSecret(cmd, "Registration token", false); err != nil {
			return c, err
		}
	}
	if removal {
		fmt.Fprintf(cmd.ErrOrStderr(), "Open %s, choose Remove on the runner, and copy its removal token.\n", t.URL()+"/settings/actions/runners")
		c.removal, err = readSecret(cmd, "Removal token", false)
	}
	return c, err
}

func renameWith(cmd *cobra.Command, c credentials, name, to string, force bool) (*runners.Record, error) {
	rec, err := runners.LoadRecord(name)
	if err != nil {
		return nil, invalid(err)
	}
	var want runners.Request
	registration, removal := c.registration, c.removal
	if c.client != nil {
		want, registration, removal, err = runners.PrepareRename(cmd.Context(), c.client, rec, to, force)
	} else {
		want, err = runners.RenamedWith(rec, to)
	}
	if err != nil {
		return nil, err
	}
	next, err := runners.RenameHost(cmd.Context(), name, want, registration, removal, force, printStep(cmd))
	if err != nil && next != nil && next.Request.Name == to { // the same command would no longer find it
		return next, &exitError{exitIncomplete, fmt.Errorf("%w\nChoose Finish setup for %s in ghrunner manager or the Desktop, or remove it", err, to)}
	}
	return next, incomplete(next, err)
}

func agreed(cmd *cobra.Command, yes bool, question string) error {
	if yes {
		return nil
	}
	if _, terminal := isTerminal(cmd); terminal && confirm(cmd, question) {
		return nil
	}
	return invalid(errors.New("pass --yes to apply without a terminal; nothing was changed"))
}

const tokensHelp = "Read the tokens this needs from standard input instead of using an account: one per line, a registration token (to add or rename) before a removal token (to remove or rename)"

func runnerRenameCommand(profile *string) *cobra.Command {
	var force, dry, yes, tokens bool
	c := &cobra.Command{Use: "rename NAME NEW", Short: "Give a runner a new name, here and on GitHub",
		Long: `GitHub cannot rename a runner, so this registers it again under the new name
and removes the old one. Its files, work folder, user, folder and Docker
access and toolchains stay. Its service restarts, so a running job is
protected: wait for it, or pass --force to cancel it. --force also goes on
when GitHub does not remove the old registration.`,
		Example: `ghrunner runner rename build web-build --dry-run
ghrunner runner rename build web-build --yes`,
		Args: cobra.ExactArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			name, to := args[0], args[1]
			plan, err := runners.PlanRename(name, to)
			if err != nil {
				return invalid(err)
			}
			if dry {
				return review(cmd, func() ([]runners.ReviewItem, error) { return plan, nil })
			}
			rec, err := runners.LoadRecord(name)
			if err != nil {
				return invalid(err)
			}
			if err := agreed(cmd, yes, "Rename "+name+" to "+to+"?"); err != nil {
				return err
			}
			creds, err := readCredentials(cmd, *profile, rec.Request.Target, !rec.Request.JIT, rec.Registered, tokens)
			if err != nil {
				return err
			}
			if rec, err = renameWith(cmd, creds, name, to, force); err != nil {
				return err
			}
			return output(cmd, rec)
		}}
	f := c.Flags()
	f.BoolVar(&force, "force", false, "Rename even if a job is running (it is cancelled) or GitHub does not remove the old name")
	f.BoolVar(&tokens, "tokens-stdin", false, tokensHelp)
	f.BoolVar(&dry, "dry-run", false, "Show what would change, without changing anything or requesting a token")
	f.BoolVarP(&yes, "yes", "y", false, "Rename without asking")
	return c
}

func runnerScaleCommand(profile *string) *cobra.Command {
	var force, dry, yes, tokens, keepName bool
	c := &cobra.Command{Use: "scale NAME JOBS", Short: "Set how many jobs a runner takes at the same time, by adding or removing copies",
		Long: `A GitHub runner takes one job at a time, so more jobs need more runners. This
adds copies of NAME with the same settings, each with its own work folder, or
removes the highest-numbered copies with their work folders and the users
setup created for them. The copies are NAME-2, NAME-3 and so on, and NAME
itself becomes NAME-1; --keep-name leaves it as it is. A copy that is running a
job is not removed unless you pass --force, which cancels the job.`,
		Example: `ghrunner runner scale build 4 --dry-run   # build-1, build-2, build-3, build-4
ghrunner runner scale build-1 2 --yes`,
		Args: cobra.ExactArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			name := args[0]
			jobs, err := strconv.Atoi(args[1])
			if err != nil {
				return invalid(errors.New("JOBS is a number from 1 to " + strconv.Itoa(runners.MaxJobs)))
			}
			plan, err := runners.PlanScale(name, jobs)
			if err != nil {
				return invalid(err)
			}
			if keepName {
				plan.Rename = ""
			}
			if dry {
				return review(cmd, func() ([]runners.ReviewItem, error) { return plan.Review(name) })
			}
			rec, err := runners.LoadRecord(name)
			if err != nil {
				return invalid(err)
			}
			if err := agreed(cmd, yes, fmt.Sprintf("Set %s to %d jobs at the same time?", name, jobs)); err != nil {
				return err
			}
			creds, err := readCredentials(cmd, *profile, rec.Request.Target, len(plan.Add) > 0 || plan.Rename != "", len(plan.Remove) > 0 || plan.Rename != "", tokens)
			if err != nil {
				return err
			}
			stopped := func(rec *runners.Record, at string, err error) error {
				return incomplete(rec, fmt.Errorf("stopped at %s; changes made before it are kept: %w", at, err))
			}
			for _, req := range plan.Add {
				if rec, err := runners.Add(cmd.Context(), req, creds.source(req.Target, false), printStep(cmd)); err != nil {
					return stopped(rec, req.Name, err)
				}
			}
			for _, copyName := range plan.Remove {
				if rec, err := removeCopy(cmd, creds, copyName, force); err != nil {
					return stopped(rec, copyName, err)
				}
			}
			if plan.Rename != "" {
				if _, err := renameWith(cmd, creds, name, plan.Rename, force); err != nil {
					return fmt.Errorf("the copies are changed, but %s was not renamed: %w", name, err)
				}
				name = plan.Rename
			}
			added := []string{}
			for _, req := range plan.Add {
				added = append(added, req.Name)
			}
			return output(cmd, map[string]any{"runner": name, "jobs": jobs, "added": added, "removed": plan.Remove})
		}}
	f := c.Flags()
	f.BoolVar(&keepName, "keep-name", false, "Leave the runner's own name as it is instead of adding -1")
	f.BoolVar(&force, "force", false, "Cancel running jobs, and remove copies even when a step fails")
	f.BoolVar(&tokens, "tokens-stdin", false, tokensHelp)
	f.BoolVar(&dry, "dry-run", false, "Show the runners it would add, remove and rename, without changing anything")
	f.BoolVarP(&yes, "yes", "y", false, "Apply without asking")
	return c
}

func removeCopy(cmd *cobra.Command, c credentials, name string, force bool) (*runners.Record, error) {
	rec, err := runners.LoadRecord(name)
	if err != nil {
		return nil, err
	}
	opts := runners.RemoveCopy(rec, force)
	rec, err = runners.Uninstall(cmd.Context(), name, opts, c.source(rec.Request.Target, true), printStep(cmd))
	if err == nil {
		leftOver(cmd, c.client, rec, opts)
	}
	return rec, err
}

// leftOver finishes a forced removal with the account and names what stays.
func leftOver(cmd *cobra.Command, client *githubapi.Client, rec *runners.Record, opts runners.RemoveOptions) {
	if client != nil && opts.Unregister && rec.Registered && len(rec.Left) > 0 {
		if err := runners.DeleteLeftOver(cmd.Context(), client, rec); err != nil {
			rec.Left = append(rec.Left, "GitHub: "+err.Error())
		}
	}
	for _, l := range rec.Left {
		fmt.Fprintln(cmd.ErrOrStderr(), "[left behind] "+l)
	}
}
