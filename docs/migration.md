# Migration

## From versions that managed GitHub Enterprise

This version manages repository and organization runners on github.com only.
Enterprise-level runners (`https://github.com/enterprises/NAME`), GitHub
Enterprise Server and GHE.com tenants are no longer supported. Nothing is
converted, moved or deleted when you update:

- **Profiles** saved for another host keep their host, login and vault
  credential. The Desktop lists them as **Unsupported host**; `ghrunner
  account list` shows their `host`. They can't be chosen as the current
  account, and every command that would use them stops with an error naming
  the host. Their credential is never sent to github.com.
- **Runners** registered to such a target keep their journal, service, user,
  folders and access. They keep running and can be started, stopped, repaired,
  inspected and removed from this computer. Reconfiguring them, and anything
  that would contact GitHub for them (registering again, unregistering, labels,
  jobs, adopting, fleet apply), is refused; this version never contacts the old host
  and never sends such a request to github.com.
- **Fleet files and templates** that name an Enterprise URL or target are
  refused when planned or applied. `fleet export` still writes such runners
  under their original target, so the file stays a faithful record; take them
  out of a copy before planning it here.
- **Backups**: profile backups and runner-state backups keep and restore these
  records unchanged.

### Export first

Keep a copy before cleaning anything up; an older version can use it on that
host:

```sh
ghrunner backup create profiles.grmbackup     # encrypted profiles, Enterprise ones included
ghrunner backup runners state.grmstate        # encrypted journals, roles and saved permissions
ghrunner fleet export > fleet.json            # runner settings, under their original URLs
```

The Desktop makes the two backups under **Accounts → Local account data** and
**Health and backup → Backup**; fleet files are
under **Tools and access**.

### Clean up safely

1. For each Enterprise runner, unregister it on its own host: open the runner
   settings page of the repository, organization or enterprise there and
   remove it, or use an older version of this application on a computer that
   can reach the host.
2. Remove it from this computer without unregistering:
   `ghrunner runner remove NAME` (no `--unregister`), or **Remove** in the
   Desktop, where *Also remove it from GitHub* is unavailable for it. Add
   `--delete-workspace` and `--delete-user` only for a folder and user that
   setup created and nothing else uses.
3. Remove each Enterprise profile: `ghrunner account remove ID`, or **Remove**
   in **Accounts**. This deletes the local credential only; revoke the token
   on its host too.

To keep using GitHub Enterprise, stay on the previous version for that host;
its data is untouched by this one.

## From runners set up by hand

`ghrunner runner adopt /path/to/actions-runner` (or **Health and backup → Adopt a
runner** in the Desktop) takes over a runner configured with `config.sh` or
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
for each job; `ghrunner runner jit NAME --jobs N` runs it under supervision with an account token kept in memory.
