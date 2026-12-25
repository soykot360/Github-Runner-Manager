package main

import (
	"errors"
	"fmt"
	"math"
	"strings"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

// canWait adds --wait to a command that would otherwise refuse, or cancel, a
// running job.
func canWait(c *cobra.Command) *cobra.Command {
	var wait bool
	run := c.RunE
	c.RunE = func(cmd *cobra.Command, args []string) error {
		if wait {
			cmd.SetContext(runners.WhenIdle(cmd.Context(), nil))
		}
		return run(cmd, args)
	}
	c.Flags().BoolVar(&wait, "wait", false, "If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting")
	c.MarkFlagsMutuallyExclusive("wait", "force")
	return c
}

// jobSettings are the flags for what a runner's jobs get.
type jobSettings struct {
	env    []string
	noEnv  bool
	cpus   float64
	memory int
}

func (s *jobSettings) add(c *cobra.Command, replaces string) {
	f := c.Flags()
	f.StringArrayVar(&s.env, "env", nil, "Variable for every job, as NAME=VALUE, such as HTTPS_PROXY=http://proxy:3128 (repeatable"+replaces+"). Kept in plain text: put secrets in GitHub's secrets")
	f.Float64Var(&s.cpus, "cpus", 0, "Most processors the runner and its jobs may use together, such as 1.5 (Linux; 0: no limit)")
	f.IntVar(&s.memory, "memory", 0, "Most memory they may use together, in MB (Linux; 0: no limit)")
}

// apply puts the flags that were given into r.
func (s *jobSettings) apply(c *cobra.Command, r *runners.Request) error {
	if s.noEnv {
		r.Env = nil
	}
	if c.Flags().Changed("env") {
		r.Env = map[string]string{}
		for _, pair := range s.env {
			name, value, ok := strings.Cut(pair, "=")
			if _, twice := r.Env[name]; !ok || twice {
				return invalid(errors.New("--env takes NAME=VALUE, once per name"))
			}
			r.Env[name] = value
		}
	}
	if c.Flags().Changed("cpus") {
		percent := math.Round(s.cpus * 100)
		if !(percent >= 0 && percent < math.MaxInt32) || percent == 0 && s.cpus != 0 {
			return invalid(errors.New("--cpus takes a number of processors such as 1.5, or 0 for no limit"))
		}
		r.CPUPercent = int(percent)
	}
	if c.Flags().Changed("memory") {
		r.MemoryMB = s.memory
	}
	return nil
}

func runnerRegisterCommand(profile *string) *cobra.Command {
	var force, dry, yes, tokens bool
	c := &cobra.Command{Use: "register NAME", Short: "Register a runner again that GitHub no longer has",
		Long: `GitHub deletes a runner that stays offline for long, and a repository or
organization administrator can delete one at any time. This registers the
runner again under its name and starts it. Its files, work folder, user,
access and settings stay.`,
		Example: "ghrunner runner register build --dry-run\nghrunner runner register build --yes",
		Args:    cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			plan, err := runners.PlanRegister(args[0])
			if err != nil {
				return invalid(err)
			}
			if dry {
				return review(cmd, func() ([]runners.ReviewItem, error) { return plan, nil })
			}
			rec, err := runners.LoadRecord(args[0])
			if err != nil {
				return invalid(err)
			}
			if err := agreed(cmd, yes, "Register "+args[0]+" again?"); err != nil {
				return err
			}
			creds, err := readCredentials(cmd, *profile, rec.Request.Target, true, false, tokens)
			if err != nil {
				return err
			}
			token, err := creds.source(rec.Request.Target, false)(cmd.Context())
			if err != nil {
				return err
			}
			rec, err = runners.RegisterHost(cmd.Context(), args[0], token, force, printStep(cmd))
			if err != nil {
				return incomplete(rec, err)
			}
			return output(cmd, rec)
		}}
	f := c.Flags()
	f.BoolVar(&force, "force", false, "Go ahead even if a job is running or its state is unknown; a running job is cancelled")
	f.BoolVar(&tokens, "tokens-stdin", false, "Read the registration token from standard input instead of using an account")
	f.BoolVar(&dry, "dry-run", false, "Show what would change, without changing anything or requesting a token")
	f.BoolVarP(&yes, "yes", "y", false, "Register without asking")
	return c
}

func runnerCleanCommand() *cobra.Command {
	var force, dry, yes bool
	c := &cobra.Command{Use: "clean NAME", Short: "Delete what jobs left in a runner's work folder to free disk space",
		Long: `Delete checkouts, downloaded actions and temporary files from the work folder.
The tool cache, the registration and all settings stay, and the next job
starts from a fresh checkout. The service stops meanwhile. A work folder that
existed before setup is never cleaned.`,
		Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			plan, err := runners.PlanClean(args[0])
			if err != nil {
				return invalid(err)
			}
			if dry {
				return review(cmd, func() ([]runners.ReviewItem, error) { return plan, nil })
			}
			if err := agreed(cmd, yes, "Delete the job files of "+args[0]+"?"); err != nil {
				return err
			}
			text, err := runners.CleanHost(cmd.Context(), args[0], force, printStep(cmd))
			if err != nil {
				return fmt.Errorf("%w (%s)", err, firstNonEmpty(text, "nothing was deleted"))
			}
			return output(cmd, map[string]string{"runner": args[0], "action": "clean", "result": text})
		}}
	f := c.Flags()
	f.BoolVar(&force, "force", false, "Clean even if a job is running or its state is unknown; a running job is cancelled")
	f.BoolVar(&dry, "dry-run", false, "Show what would be deleted and kept, without changing anything")
	f.BoolVarP(&yes, "yes", "y", false, "Clean without asking")
	return canWait(c)
}
