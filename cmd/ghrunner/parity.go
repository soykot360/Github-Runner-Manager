package main

import (
	"sort"
	"strings"

	"github.com/spf13/cobra"
	"github.com/spf13/pflag"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
	"github.com/soykot360/Github-Runner-Manager/internal/toolchain"
)

// Commands that carry out exactly the request they are given. Their dry run
// shows that request and sends nothing; commands that work out a plan
// (runner add, remove, update, toolchain, fleet plan) have their own.
var plainDryRun = map[string]bool{
	"ghrunner access grant": true, "ghrunner access revoke": true,
	"ghrunner backup restore-runners": true, "ghrunner backup rotate-key": true,
	"ghrunner groups add-runner": true, "ghrunner groups remove-runner": true,
	"ghrunner groups allow-repo": true, "ghrunner groups deny-repo": true,
	"ghrunner runner delete-remote": true, "ghrunner runner labels": true, "ghrunner runner deps": true,
	"ghrunner workflow cancel": true, "ghrunner workflow dispatch": true, "ghrunner workflow rerun": true,
}

// finish adds the shared dry run and argument completion to every command.
func finish(c *cobra.Command) {
	for _, sub := range c.Commands() {
		finish(sub)
	}
	if plainDryRun[c.CommandPath()] && c.Flags().Lookup("dry-run") == nil {
		var dry bool
		c.Flags().BoolVar(&dry, "dry-run", false, "Show the change this would make, without making or sending it")
		run := c.RunE
		c.RunE = func(cmd *cobra.Command, args []string) error {
			if !dry {
				return run(cmd, args)
			}
			options := map[string]string{}
			cmd.Flags().Visit(func(f *pflag.Flag) {
				if f.Name != "dry-run" && !strings.Contains(f.Name, "token") && !strings.Contains(f.Name, "passphrase") {
					options[f.Name] = f.Value.String()
				}
			})
			return output(cmd, map[string]any{"command": cmd.CommandPath(), "arguments": args, "options": options, "result": "dry run: nothing was changed or sent"})
		}
	}
	if c.ValidArgsFunction != nil || len(strings.Fields(c.Use)) < 2 {
		return
	}
	switch strings.Fields(c.Use)[1] {
	case "NAME", "SOURCE":
		if strings.HasPrefix(c.CommandPath(), "ghrunner runner ") {
			c.ValidArgsFunction = completeRunners
		}
	case "TOOL":
		c.ValidArgsFunction = completeTools
	}
}

func completeRunners(_ *cobra.Command, args []string, _ string) ([]string, cobra.ShellCompDirective) {
	if len(args) > 0 {
		return nil, cobra.ShellCompDirectiveNoFileComp
	}
	recs, err := runners.List()
	if err != nil {
		return nil, cobra.ShellCompDirectiveError
	}
	var names []string
	for _, r := range recs {
		names = append(names, r.Request.Name)
	}
	return names, cobra.ShellCompDirectiveNoFileComp
}

func completeTools(_ *cobra.Command, args []string, _ string) ([]string, cobra.ShellCompDirective) {
	if len(args) > 0 {
		return nil, cobra.ShellCompDirectiveNoFileComp
	}
	var names []string
	for name := range toolchain.Catalogs {
		names = append(names, name)
	}
	sort.Strings(names)
	return names, cobra.ShellCompDirectiveNoFileComp
}
