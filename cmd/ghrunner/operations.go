package main

import (
	"context"
	"encoding/csv"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

func preflightCommand() *cobra.Command {
	var target, workspace string
	cmd := &cobra.Command{Use: "preflight", Short: "Check disk space, the workspace mount, GitHub connectivity and dependencies before setup",
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			t, err := runners.ParseTarget(firstNonEmpty(target, "https://github.com/octo/example"))
			if err != nil {
				return invalid(err)
			}
			checks := runners.Preflight(cmd.Context(), runners.Request{Target: t, Name: defaultRunnerName(), Workspace: workspace})
			if err := output(cmd, checks); err != nil {
				return err
			}
			for _, c := range checks {
				if !c.OK {
					return errors.New("preflight found problems: " + c.Name)
				}
			}
			return nil
		}}
	cmd.Flags().StringVar(&target, "url", "", "Repository, organization or enterprise URL (decides which GitHub hosts are checked)")
	cmd.Flags().StringVar(&workspace, "workspace", "", "Planned work folder")
	return cmd
}

func monitorCommand(profile *string) *cobra.Command {
	var withGitHub, failOnAlert bool
	var format string
	var watch int
	cmd := &cobra.Command{Use: "monitor", Short: "Report memory, load, disk, runner services and alerts",
		Long: `Alerts: a stopped runner service, low disk (under 5 GiB or 10%), low memory
(under 5%), a runner GitHub reports offline (with --github), and runner
problems. --format csv writes one row per runner for spreadsheets.
--fail-on-alert exits 1 when there is an alert, for schedulers and probes.
--watch repeats every N seconds until interrupted.`,
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			for {
				items, err := runners.Inventory()
				if err != nil {
					return err
				}
				if withGitHub {
					for i := range items {
						t := items[i].Record.Request.Target
						ctx, cancel := context.WithTimeout(cmd.Context(), 20*time.Second)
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
				h := runners.HostHealth(items)
				switch format {
				case "json":
					err = output(cmd, h)
				case "csv":
					w := csv.NewWriter(cmd.OutOrStdout())
					_ = w.Write([]string{"time", "runner", "target", "service_running", "github_status", "busy", "problem"})
					for _, s := range h.Runners {
						status, busy := "", ""
						if s.GitHub != nil {
							status, busy = s.GitHub.Status, strconv.FormatBool(s.GitHub.Busy)
						}
						_ = w.Write([]string{h.Time.Format(time.RFC3339), s.Record.Request.Name, s.Record.Request.Target.URL(), strconv.FormatBool(s.Service.Running), status, busy, s.Problem})
					}
					w.Flush()
					err = w.Error()
				default:
					return invalid(errors.New("--format is json or csv"))
				}
				if err != nil {
					return err
				}
				if watch <= 0 {
					if failOnAlert && len(h.Alerts) > 0 {
						return fmt.Errorf("%d alerts", len(h.Alerts))
					}
					return nil
				}
				select {
				case <-cmd.Context().Done():
					return nil
				case <-time.After(time.Duration(watch) * time.Second):
				}
			}
		}}
	cmd.Flags().BoolVar(&withGitHub, "github", false, "Also read online, offline and busy state from GitHub with an account")
	cmd.Flags().BoolVar(&failOnAlert, "fail-on-alert", false, "Exit 1 when there is an alert")
	cmd.Flags().StringVar(&format, "format", "json", "json or csv")
	cmd.Flags().IntVar(&watch, "watch", 0, "Repeat every N seconds")
	return cmd
}

func workflowCommand(profile *string) *cobra.Command {
	cmd := &cobra.Command{Use: "workflow", Short: "List, dispatch, cancel and re-run workflow runs"}
	var host string
	client := func(ctx context.Context) (*githubapi.Client, error) {
		return accountClient(ctx, *profile, firstNonEmpty(host, "github.com"))
	}
	cmd.PersistentFlags().StringVar(&host, "host", "github.com", "GitHub host (GitHub Enterprise Server hostname)")
	var status string
	var count int
	runs := &cobra.Command{Use: "runs OWNER/REPO", Short: "List recent workflow runs", Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			c, err := client(cmd.Context())
			if err != nil {
				return err
			}
			list, err := c.WorkflowRuns(cmd.Context(), args[0], status, count)
			if err != nil {
				return err
			}
			return output(cmd, list)
		}}
	runs.Flags().StringVar(&status, "status", "", "queued, in_progress, completed, failure, …")
	runs.Flags().IntVar(&count, "limit", 20, "How many runs (at most 100)")
	var ref string
	var inputs []string
	dispatch := &cobra.Command{Use: "dispatch OWNER/REPO WORKFLOW", Short: "Start a workflow that has a workflow_dispatch trigger", Args: cobra.ExactArgs(2),
		RunE: func(cmd *cobra.Command, args []string) error {
			values := map[string]string{}
			for _, kv := range inputs {
				k, v, ok := strings.Cut(kv, "=")
				if !ok {
					return invalid(errors.New("inputs are NAME=VALUE"))
				}
				values[k] = v
			}
			c, err := client(cmd.Context())
			if err != nil {
				return err
			}
			id, err := c.DispatchWorkflow(cmd.Context(), args[0], args[1], ref, values)
			if err != nil {
				return err
			}
			result := map[string]any{"repository": args[0], "workflow": args[1], "ref": ref, "result": "dispatched"}
			if id > 0 {
				result["run_id"] = id
			}
			return output(cmd, result)
		}}
	dispatch.Flags().StringVar(&ref, "ref", "main", "Branch or tag")
	dispatch.Flags().StringArrayVar(&inputs, "input", nil, "Workflow input NAME=VALUE (repeatable)")
	runOp := func(use, short string, do func(context.Context, *githubapi.Client, string, int64) error) *cobra.Command {
		return &cobra.Command{Use: use + " OWNER/REPO RUN_ID", Short: short, Args: cobra.ExactArgs(2),
			RunE: func(cmd *cobra.Command, args []string) error {
				id, err := strconv.ParseInt(args[1], 10, 64)
				if err != nil {
					return invalid(errors.New("RUN_ID is a number"))
				}
				c, err := client(cmd.Context())
				if err != nil {
					return err
				}
				if err := do(cmd.Context(), c, args[0], id); err != nil {
					return err
				}
				return output(cmd, map[string]string{"repository": args[0], "run": args[1], "result": use})
			}}
	}
	var failed bool
	rerun := runOp("rerun", "Run a finished workflow run again", func(ctx context.Context, c *githubapi.Client, repo string, id int64) error {
		return c.RerunRun(ctx, repo, id, failed)
	})
	rerun.Flags().BoolVar(&failed, "failed", false, "Only the failed jobs")
	cmd.AddCommand(runs, dispatch, runOp("cancel", "Cancel a queued or running workflow run", func(ctx context.Context, c *githubapi.Client, repo string, id int64) error {
		return c.CancelRun(ctx, repo, id)
	}), rerun)
	return cmd
}
