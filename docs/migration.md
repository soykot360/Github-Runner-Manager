# Migration

## From runners set up by hand

`ghrunner runner adopt /path/to/actions-runner` (or **Operations → Runners →
Adopt** in the Desktop) takes over a runner configured with `config.sh` or
`config.cmd`. It keeps the GitHub registration, labels, group and history,
installs a managed copy for a dedicated restricted account, removes the old
service, and records everything in a journal so removal can undo it. With an
account, the runner's custom labels are kept and a busy runner is refused
unless you pass `--force`. Review the plan first with `--dry-run`.

## To another computer

Runner registrations belong to one computer and are not copied. Move the
rest, then set the runners up again:

1. On the old computer: `ghrunner backup create profiles.grmbackup`
   (encrypted accounts) and `ghrunner fleet export > fleet.json` (runner
   settings). `ghrunner backup runners state.grmstate` keeps journals, roles
   and saved permissions, encrypted, for reference.
2. On the new computer: `ghrunner backup restore profiles.grmbackup`, then
   `ghrunner fleet plan fleet.json` and `ghrunner fleet apply fleet.json`.
   Review paths in the file first: workspaces and shared folders must exist.
3. Remove the old runners (`ghrunner runner remove NAME`) so GitHub does not
   keep offline registrations; `ghrunner runner delete-remote` removes one
   whose computer is gone.

## From the standard to the restricted profile

The profile cannot change in place. Clone the runner with the restricted
profile under a new name (`ghrunner runner clone OLD --name NEW`), check it
takes jobs, then remove the old one.

## Between application versions

The profile database migrates itself when it opens (schema version 3), and
runner journals stay readable. Update the CLI and the Desktop together: the
helper refuses a request from a different protocol version. Runner versions
are separate: `ghrunner runner update NAME` installs a verified release beside
the current one and `ghrunner runner rollback NAME` returns to it.

## From hand-written JIT or ephemeral scripts

`ghrunner runner add --jit ...` creates a runner that registers just in time
for each job; `ghrunner runner jit NAME --jobs N` (or **Operations → Runners →
Serve jobs**) runs it under supervision with an account token kept in memory.
