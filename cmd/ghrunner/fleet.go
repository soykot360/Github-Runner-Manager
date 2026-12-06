package main

import (
	"context"
	"errors"
	"fmt"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

func fleetCommand(profile *string) *cobra.Command {
	cmd := &cobra.Command{Use: "fleet", Short: "Declare this computer's runners in a file; plan and apply the difference",
		Long: `A fleet file is JSON or YAML: "defaults" is a template every runner starts from,
each entry in "runners" overrides it, "url" may stand in for "target", and
"prune": true removes managed runners the file does not list.

  {"defaults": {"url": "https://github.com/acme", "labels": ["build"], "docker": true},
   "runners": [{"name": "build-01"}, {"name": "build-02", "labels": ["build", "gpu"]}]}

plan shows what apply would add, reconfigure in place, remove or leave alone.
Changes that need a runner set up again are conflicts: apply refuses the whole
plan until they are resolved. apply uses an account for registration tokens,
labels, groups and unregistering.`}
	load := func(path string) ([]runners.FleetChange, error) {
		data, err := readLimited(path, 1<<20)
		if err != nil {
			return nil, err
		}
		want, prune, err := runners.ParseFleet(data)
		if err != nil {
			return nil, invalid(err)
		}
		have, err := runners.ListStrict()
		if err != nil {
			return nil, err
		}
		return runners.PlanFleet(want, prune, have), nil
	}
	plan := &cobra.Command{Use: "plan FILE", Short: "Show what apply would change, changing nothing", Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			changes, err := load(args[0])
			if err != nil {
				return err
			}
			return output(cmd, changes)
		}}
	var force, yes bool
	apply := &cobra.Command{Use: "apply FILE", Short: "Make this computer's runners match the file", Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			changes, err := load(args[0])
			if err != nil {
				return err
			}
			pending := 0
			for _, c := range changes {
				if c.Action != "unchanged" {
					pending++
				}
			}
			if pending == 0 {
				return output(cmd, changes)
			}
			if err := output(cmd, changes); err != nil {
				return err
			}
			if !yes && !confirm(cmd, fmt.Sprintf("Apply %d changes?", pending)) {
				return errors.New("cancelled; nothing was changed")
			}
			account := func(ctx context.Context, host string) (*githubapi.Client, error) {
				return accountClient(ctx, *profile, host)
			}
			done, err := runners.ApplyFleet(cmd.Context(), changes, account, force, printStep(cmd))
			if outErr := output(cmd, done); outErr != nil {
				return outErr
			}
			return err
		}}
	apply.Flags().BoolVar(&force, "force", false, "Go ahead while a job may be running; it is cancelled")
	apply.Flags().BoolVarP(&yes, "yes", "y", false, "Apply without asking")
	export := &cobra.Command{Use: "export", Short: "Print this computer's managed runners as a fleet file", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			have, err := runners.ListStrict()
			if err != nil {
				return err
			}
			data, err := runners.ExportFleet(have)
			if err != nil {
				return err
			}
			_, err = fmt.Fprintln(cmd.OutOrStdout(), string(data))
			return err
		}}
	cmd.AddCommand(plan, apply, export)
	return cmd
}
