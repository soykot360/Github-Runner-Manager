package main

import (
	"encoding/json"
	"errors"
	"os"

	"github.com/spf13/cobra"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

func auditCommand() *cobra.Command {
	cmd := &cobra.Command{Use: "audit", Short: "Read and check the trail of changes runner setup made on this computer",
		Long: `Every change the privileged helper makes (setup, repair, update, rollback,
start, stop, removal, dependency installs) is recorded with who asked, when
and the result. Entries form a hash chain; verify reports any edited, missing
or reordered entry. The trail is readable by administrators only, so each
command asks for administrator authorization. Keep the head hash that verify
prints somewhere else to also detect a rewritten trail.`}
	var limit int
	list := &cobra.Command{Use: "list", Short: "Show the newest audit entries", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			text, err := runners.Audit(cmd.Context(), "list", limit)
			if err != nil {
				return err
			}
			var entries []runners.AuditEntry
			if err := json.Unmarshal([]byte(text), &entries); err != nil {
				return errors.New("unreadable audit reply")
			}
			return output(cmd, entries)
		}}
	list.Flags().IntVar(&limit, "limit", 200, "How many of the newest entries to show (at most 10000)")
	verify := &cobra.Command{Use: "verify", Short: "Check every entry's hash and link; exits 1 if the trail was changed", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			text, err := runners.Audit(cmd.Context(), "verify", 0)
			if err != nil {
				return err
			}
			var report runners.AuditReport
			if err := json.Unmarshal([]byte(text), &report); err != nil {
				return errors.New("unreadable audit reply")
			}
			if err := output(cmd, report); err != nil {
				return err
			}
			if !report.OK {
				return errors.New("the audit trail failed verification: " + report.Problem)
			}
			return nil
		}}
	export := &cobra.Command{Use: "export FILE", Short: "Write the kept audit entries as JSON Lines, exactly as recorded", Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			text, err := runners.Audit(cmd.Context(), "export", 0)
			if err != nil {
				return err
			}
			f, err := os.OpenFile(args[0], os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
			if err != nil {
				return invalid(err)
			}
			_, werr := f.WriteString(text)
			if err := errors.Join(werr, f.Close()); err != nil {
				return err
			}
			return output(cmd, map[string]string{"path": args[0]})
		}}
	cmd.AddCommand(list, verify, export)
	return cmd
}

func accessCommand() *cobra.Command {
	cmd := &cobra.Command{Use: "access", Short: "Give OS users or groups a role for runners set up on this computer",
		Long: `Without a role, people manage only the runners they set up themselves.
  admin     every operation on every runner, roles and the audit trail
  operator  start, stop, restart, repair, update, roll back, logs, dependencies on every runner
  auditor   logs of every runner and the audit trail
  viewer    listing only (needs no role; recorded for your policy)
On Linux and macOS, granting a role to someone who is not an administrator
adds a sudo rule that lets them authorize only this program's helper, with
their own password; the helper then enforces the role. On Windows only
administrators can authorize the helper. Changes are recorded in the audit
trail. Administrators of this computer manage roles.`}
	var userName, groupName string
	change := func(action string) *cobra.Command {
		c := &cobra.Command{Use: action + " ROLE", Short: map[string]string{"grant": "Give a role to a user or group", "revoke": "Take a role back"}[action],
			Args: cobra.ExactArgs(1),
			RunE: func(cmd *cobra.Command, args []string) error {
				kind, name := "user", userName
				if (userName == "") == (groupName == "") {
					return invalid(errors.New("pass exactly one of --user or --group"))
				}
				if groupName != "" {
					kind, name = "group", groupName
				}
				v, err := runners.Access(cmd.Context(), action, args[0], kind, name)
				if err != nil {
					return err
				}
				return output(cmd, v)
			}}
		c.Flags().StringVar(&userName, "user", "", "OS account name")
		c.Flags().StringVar(&groupName, "group", "", "OS group name")
		return c
	}
	list := &cobra.Command{Use: "list", Short: "Show granted roles", Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			v, err := runners.Access(cmd.Context(), "list", "", "", "")
			if err != nil {
				return err
			}
			return output(cmd, v)
		}}
	cmd.AddCommand(list, change("grant"), change("revoke"))
	return cmd
}
