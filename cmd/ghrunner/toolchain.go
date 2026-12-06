package main

import (
	"errors"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
	"github.com/soykot360/Github-Runner-Manager/internal/toolchain"
)

func toolchainCommand() *cobra.Command {
	cmd := &cobra.Command{Use: "toolchain", Short: "Install verified Node.js, Python, Go, Java and .NET builds for runners",
		Long: `Toolchains come from their publishers (nodejs.org, actions/python-versions,
go.dev, Eclipse Temurin, Microsoft) and are checked against the SHA-256 or
SHA-512 each publisher gives. One read-only copy is kept in a shared store;
each runner gets a link to it in its own tool cache, or a writable copy with
--copy, so actions/setup-node, setup-python, setup-go, setup-java find the
version without downloading. Changes to a runner's tool cache are made as the
runner user, and each install is proven by running the tool as that user.
Several versions live side by side; update installs the newest version the
pin allows beside the current one and rollback removes it again.
VERSION is exact (22.11.0), a prefix (22, 22.11), latest, or lts (Node, Java).`}

	var runnerNames []string
	var all, copyIt, purge, dry bool
	targets := func(c *cobra.Command) {
		c.Flags().StringArrayVar(&runnerNames, "runner", nil, "Managed runner to change (repeatable)")
		c.Flags().BoolVar(&all, "all", false, "Every managed runner (administrators)")
	}
	request := func(action, tool, spec string) (runners.ToolRequest, error) {
		if all == (len(runnerNames) > 0) {
			return runners.ToolRequest{}, errors.New("choose runners with --runner, or --all")
		}
		if _, err := toolchain.Lookup(tool); err != nil {
			return runners.ToolRequest{}, err
		}
		if err := toolchain.ValidSpec(spec); err != nil {
			return runners.ToolRequest{}, err
		}
		return runners.ToolRequest{Action: action, Tool: tool, Spec: spec, Runners: runnerNames, Copy: copyIt, Purge: purge}, nil
	}
	apply := func(c *cobra.Command, req runners.ToolRequest) error {
		if dry {
			cat, _ := toolchain.Lookup(req.Tool)
			spec := req.Spec
			if req.Action == "update" && spec == "" {
				spec = "latest"
			}
			var art any = "no download"
			if req.Action == "install" || req.Action == "update" || req.Action == "repair" {
				a, err := cat.Resolve(c.Context(), spec, runners.ToolPlatform())
				if err != nil {
					return err
				}
				art = a
			}
			return output(c, map[string]any{"request": req, "artifact": art})
		}
		st, err := runners.ChangeToolchain(c.Context(), req, printStep(c))
		if err != nil {
			return err
		}
		return output(c, st)
	}
	action := func(use, short, action string, args int) *cobra.Command {
		c := &cobra.Command{Use: use, Short: short, Args: cobra.ExactArgs(args),
			RunE: func(c *cobra.Command, a []string) error {
				spec := ""
				if len(a) > 1 {
					spec = a[1]
				}
				req, err := request(action, a[0], spec)
				if err != nil {
					return invalid(err)
				}
				return apply(c, req)
			}}
		targets(c)
		c.Flags().BoolVar(&dry, "dry-run", false, "Show what would be downloaded and changed, without changing anything")
		return c
	}
	install := action("install TOOL VERSION", "Download, verify and add a version to runners", "install", 2)
	install.Flags().BoolVar(&copyIt, "copy", false, "Give each runner a writable copy instead of a link to the shared read-only copy")
	remove := action("remove TOOL VERSION", "Remove a version from runners", "remove", 2)
	remove.Flags().BoolVar(&purge, "purge", false, "Also delete the shared copy when no runner links to it")
	var updateSpec string
	update := action("update TOOL", "Install the newest version the pin allows beside the current one", "update", 1)
	update.Flags().StringVar(&updateSpec, "version", "", "Use this version or prefix instead of the pin")
	update.RunE = func(c *cobra.Command, a []string) error {
		req, err := request("update", a[0], updateSpec)
		if err != nil {
			return invalid(err)
		}
		return apply(c, req)
	}
	pin := action("pin TOOL VERSION", "Limit update to a version or prefix (\"\" removes the pin)", "pin", 2)

	catalog := &cobra.Command{Use: "versions TOOL", Short: "List the versions the publisher offers for this computer", Args: cobra.ExactArgs(1),
		RunE: func(c *cobra.Command, a []string) error {
			cat, err := toolchain.Lookup(a[0])
			if err != nil {
				return invalid(err)
			}
			vs, err := cat.Versions(c.Context(), runners.ToolPlatform())
			if err != nil {
				return err
			}
			return output(c, vs)
		}}
	list := &cobra.Command{Use: "list", Short: "Show stored versions, what each runner has, pins and history", Args: cobra.NoArgs,
		RunE: func(c *cobra.Command, _ []string) error {
			st, err := runners.LoadToolState()
			if err != nil {
				return err
			}
			return output(c, st)
		}}
	cmd.AddCommand(catalog, list, install, update, pin, remove,
		action("rollback TOOL", "Remove the version the last update added", "rollback", 1),
		action("repair TOOL VERSION", "Download and verify a version again and re-add it where it is used", "repair", 2))
	return cmd
}
