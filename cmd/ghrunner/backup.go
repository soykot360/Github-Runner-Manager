package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"

	"github.com/spf13/cobra"
	"golang.org/x/term"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

func backupCommand() *cobra.Command {
	cmd := &cobra.Command{Use: "backup", Short: "Back up and restore local account profiles and runner state"}
	cmd.AddCommand(backupFileCommand(false), backupFileCommand(true), runnerStateCommand(false), runnerStateCommand(true),
		&cobra.Command{Use: "rotate-key", Short: "Re-encrypt the account database with a new key kept in the OS vault", Args: cobra.NoArgs,
			RunE: func(cmd *cobra.Command, _ []string) error {
				return withProfiles(cmd.Context(), func(p *accounts.Profiles) error {
					if err := p.RotateKey(); err != nil {
						return err
					}
					return output(cmd, map[string]bool{"rotated": true})
				})
			}})
	return cmd
}

// runnerStateCommand saves or restores runner journals and roles. They hold
// no secrets, so the file is checksummed rather than encrypted.
func runnerStateCommand(restore bool) *cobra.Command {
	name, short := "runners FILE", "Save the runner journals and roles of this computer (administrator)"
	if restore {
		name, short = "restore-runners FILE", "Bring back lost runner journals for runners still installed here, and roles if none are set (administrator)"
	}
	return &cobra.Command{Use: name, Short: short, Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			if restore {
				data, err := readLimited(args[0], 64<<20)
				if err != nil {
					return invalid(err)
				}
				var b runners.StateBackup
				if err := json.Unmarshal(data, &b); err != nil {
					return invalid(errors.New("not a runner state backup"))
				}
				report, err := runners.RestoreState(cmd.Context(), b)
				if err != nil {
					return err
				}
				return output(cmd, report)
			}
			b, err := runners.BackupState(cmd.Context())
			if err != nil {
				return err
			}
			data, err := json.MarshalIndent(b, "", "  ")
			if err != nil {
				return err
			}
			f, err := os.OpenFile(args[0], os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
			if err != nil {
				return invalid(err)
			}
			_, werr := f.Write(data)
			if err := errors.Join(werr, f.Sync(), f.Close()); err != nil {
				return err
			}
			return output(cmd, map[string]any{"backup": args[0], "runners": len(b.Records), "checksum": b.Checksum})
		}}
}

func readLimited(path string, limit int64) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err == nil && int64(len(data)) > limit {
		err = errors.New("file is too large")
	}
	return data, err
}

func backupFileCommand(restore bool) *cobra.Command {
	var fromStdin bool
	name, description := "create", "Save an encrypted backup of profile metadata"
	if restore {
		name, description = "restore", "Merge profiles from an encrypted backup"
	}
	cmd := &cobra.Command{
		Use:   name + " FILE",
		Short: description,
		Args:  cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			passphrase, err := readBackupPassphrase(cmd, fromStdin, !restore)
			if err != nil {
				return err
			}
			defer clear(passphrase)
			return withProfiles(cmd.Context(), func(p *accounts.Profiles) error {
				if restore {
					count, err := p.Restore(cmd.Context(), args[0], passphrase)
					if err != nil {
						return err
					}
					return output(cmd, map[string]int{"restored_profiles": count})
				}
				if err := p.Backup(cmd.Context(), args[0], passphrase); err != nil {
					return err
				}
				return output(cmd, map[string]string{"backup": args[0]})
			})
		},
	}
	cmd.Flags().BoolVar(&fromStdin, "passphrase-stdin", false, "Read one passphrase from redirected input")
	return cmd
}

func readBackupPassphrase(cmd *cobra.Command, fromStdin, confirm bool) ([]byte, error) {
	in := cmd.InOrStdin()
	if f, ok := in.(*os.File); ok && term.IsTerminal(int(f.Fd())) {
		prompt := func(label string) ([]byte, error) {
			fmt.Fprint(cmd.ErrOrStderr(), label)
			value, err := term.ReadPassword(int(f.Fd()))
			fmt.Fprintln(cmd.ErrOrStderr())
			return value, err
		}
		first, err := prompt("Backup passphrase: ")
		if err != nil || !confirm {
			return first, err
		}
		second, err := prompt("Confirm backup passphrase: ")
		defer clear(second)
		if err != nil || !bytes.Equal(first, second) {
			clear(first)
			return nil, errors.New("backup passphrases did not match")
		}
		return first, nil
	}
	if !fromStdin {
		return nil, errors.New("use a terminal or pass --passphrase-stdin with redirected input")
	}
	const max = 1024
	data, err := io.ReadAll(io.LimitReader(in, max+3))
	line := bytes.TrimSuffix(bytes.TrimSuffix(data, []byte("\n")), []byte("\r"))
	if err != nil || len(line) > max || bytes.ContainsAny(line, "\r\n") {
		clear(data)
		return nil, errors.New("expected one backup passphrase")
	}
	return line, nil
}
