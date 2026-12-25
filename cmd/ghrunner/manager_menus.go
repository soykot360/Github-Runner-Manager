package main

import (
	"errors"
	"fmt"
	"maps"
	"os"
	"runtime"
	"slices"
	"strconv"
	"strings"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

type savedAccount struct {
	ID          string `json:"id"`
	Login       string `json:"login"`
	DisplayName string `json:"display_name"`
	Method      string `json:"method"`
	Host        string `json:"host"`
	Default     bool   `json:"default"`
}

func (a savedAccount) name() string {
	if a.DisplayName != "" {
		return a.DisplayName + " (" + a.Login + ")"
	}
	return a.Login
}

func (m *manager) accounts() []savedAccount {
	var list []savedAccount
	if err := m.read(&list, "account list"); err != nil {
		fmt.Fprintln(m.out, "Accounts are unavailable: "+err.Error())
	}
	return list
}

// useAccount picks the session's account: the default one unless chosen.
func (m *manager) useAccount(list []savedAccount) {
	for _, a := range list {
		if a.ID == m.account {
			m.login = a.Login
			return
		}
	}
	m.account, m.login = "", ""
	for _, a := range list {
		if a.Default || len(list) == 1 {
			m.account, m.login = a.ID, a.Login
		}
	}
}

func (m *manager) needAccount() string {
	if m.account == "" {
		return "needs a saved account: add or choose one under Accounts"
	}
	return ""
}

func (m *manager) home() error {
	m.useAccount(m.accounts())
	return m.menu("GitHub Runner Manager", func() ([]item, error) {
		return []item{
			{label: "Runners on this computer", detail: "status, start, stop, repair, update, remove", do: m.localRunners},
			{label: "Runners on GitHub", detail: "repository and organization runners, labels, groups, delete", why: m.needAccount(), do: m.githubRunners},
			{label: "Add a runner", detail: "with a saved account or a registration token", do: func() error { return m.addRunner("") }},
			{label: "Accounts", detail: "connect, choose, verify, remove", do: m.accountMenu},
			{label: "Operations", detail: "health, libraries, toolchains, fleet, workflows, audit, backups, updates", do: m.operations},
		}, nil
	})
}

// ---- runners on this computer ----------------------------------------------

func legacy(t runners.Target) bool { return t.Host != "" && t.Host != "github.com" }

func describe(s runners.Status) string {
	r := s.Record
	state := []string{r.Request.Target.Scope + " " + r.Request.Target.Name}
	switch {
	case !r.Installed:
		state = append(state, "setup unfinished")
	case s.Service.Running:
		state = append(state, "running")
	default:
		state = append(state, "stopped")
	}
	if s.Service.StartAtBoot {
		state = append(state, "starts at boot")
	} else {
		state = append(state, "not at boot")
	}
	if s.GitHub != nil {
		gh := "GitHub " + s.GitHub.Status
		if s.GitHub.Busy {
			gh += ", busy"
		}
		state = append(state, gh)
	}
	if s.Problem != "" {
		state = append(state, "! "+s.Problem)
	}
	return strings.Join(state, " · ")
}

func (m *manager) localStatus() ([]runners.Status, error) {
	var list []runners.Status
	var err error
	if m.account != "" {
		err = m.read(&list, "runner list", "--github")
	} else {
		err = m.read(&list, "runner list")
	}
	return list, err
}

func (m *manager) localRunners() error {
	return m.menu("Runners on this computer", func() ([]item, error) {
		list, err := m.localStatus()
		items := []item{
			{label: "Add a runner", do: func() error { return m.addRunner("") }},
			{label: "Adopt a runner folder", detail: "a runner you set up by hand with config.sh or config.cmd", do: m.adopt},
		}
		for _, s := range list {
			s := s
			if s.Record == nil {
				continue
			}
			items = append(items, item{label: s.Record.Request.Name, detail: describe(s), do: func() error { return m.runnerMenu(s.Record.Request.Name) }})
		}
		return items, err
	})
}

func (m *manager) find(name string) (runners.Status, error) {
	list, err := m.localStatus()
	for _, s := range list {
		if s.Record != nil && s.Record.Request.Name == name {
			return s, nil
		}
	}
	if err == nil {
		err = errors.New(name + " is no longer set up here")
	}
	return runners.Status{}, err
}

func (m *manager) runnerMenu(name string) error {
	return m.menu("Runner "+name, func() ([]item, error) {
		s, err := m.find(name)
		if err != nil {
			return nil, err
		}
		r := s.Record
		req := r.Request
		old := legacy(req.Target)
		onGitHub := ""
		switch {
		case old:
			onGitHub = "it is registered on " + req.Target.Host + ", which this version does not manage"
		case s.GitHub == nil:
			onGitHub = "needs a saved account and the runner registered on GitHub"
		}
		notRepo := ""
		if req.Target.Scope != "repo" {
			notRepo = "recent jobs are read per repository; this is an organization runner"
		}
		entry := func(label, detail, why string, do func() error) item {
			return item{label: label, detail: detail, why: why, do: do}
		}
		control := func(label, path string) item {
			return entry(label, "", "", func() error {
				return m.apply(path, []string{name}, change{canSkip: path == "runner stop" || path == "runner restart"})
			})
		}
		items := []item{
			entry("Status", describe(s), "", func() error {
				m.printValue("  ", map[string]any{"runner version": r.Version, "user": req.User, "workspace": r.Workspace, "labels": strings.Join(req.Labels, ", "),
					"registered": r.Registered, "service installed": r.Installed, "previous version": r.PreviousVersion})
				for _, c := range r.Controls {
					fmt.Fprintf(m.out, "  control %s: enforced=%v %s\n", c.Name, c.Enforced, c.Detail)
				}
				return nil
			}),
			control("Start", "runner start"),
			control("Stop", "runner stop"),
			control("Restart", "runner restart"),
			control("Start at boot", "runner enable"),
			control("Don't start at boot", "runner disable"),
		}
		if r.Registered {
			items = append(items, entry("Repair", "reinstall the service, reapply user, folders and access", "", func() error {
				return m.apply("runner repair", []string{name}, change{canSkip: true})
			}), entry("Register again", "when GitHub no longer has this runner", map[bool]string{true: onGitHub}[old], func() error {
				return m.apply("runner register", []string{name}, m.withTokens(req, true, false, change{canSkip: true, ask: "Register " + name + " again?"}))
			}))
		} else {
			why := ""
			if old {
				why = "its target host is no longer managed; remove it from this computer instead"
			}
			items = append(items, entry("Finish setup", "continue from the failed step with the same settings", why, func() error { return m.resume(req) }))
		}
		items = append(items,
			entry("Clean work folder", "delete what jobs left there to free disk space", "", func() error {
				return m.apply("runner clean", []string{name}, change{canSkip: true, ask: "Delete these files?"})
			}),
			entry("Logs", "service and runner diagnostics, secrets removed", "", func() error { return m.show("runner logs", name) }),
			entry("Recent jobs", "", firstNonEmpty(onGitHub, notRepo), func() error { return m.show("runner jobs", req.Target.Name, name) }),
			entry("Edit labels", "custom labels on GitHub", onGitHub, func() error {
				return m.editLabels(req.Target.Scope, req.Target.Name, strconv.FormatInt(s.GitHub.ID, 10), req.Labels)
			}),
			entry("Change runner version", "install another official version beside this one", map[bool]string{true: "the service is not installed"}[!r.Installed], func() error {
				version, err := m.ask("Version (empty: the pinned one, or latest, or e.g. 2.338.2)", "")
				if err != nil {
					return err
				}
				args := []string{name}
				if version != "" {
					args = append(args, "--version", version)
				}
				return m.apply("runner update", args, change{canSkip: true})
			}),
			entry("Roll back version", "to "+firstNonEmpty(r.PreviousVersion, "the version the last update replaced"), map[bool]string{true: "no earlier version is kept"}[r.PreviousVersion == ""], func() error {
				return m.apply("runner rollback", []string{name}, change{canSkip: true})
			}),
			entry("Reconfigure", "labels, group, boot, Docker, outbound, folders, variables, limits", "", func() error { return m.reconfigure(req) }),
			entry("Clone", "new runner with these settings", "", func() error { return m.clone(req) }),
			entry("Rename", "here and on GitHub; it registers again", map[bool]string{true: onGitHub}[old], func() error {
				to, err := m.required("New name (now "+name+")", "")
				if err != nil {
					return err
				}
				if err := m.apply("runner rename", []string{name, to}, m.withTokens(req, !req.JIT, r.Registered, change{canSkip: true, ask: "Rename " + name + " to " + to + "?",
					anyway: "Rename it anyway? If GitHub keeps the old name, delete it there."})); err != nil {
					return err
				}
				return m.leftFor(name)
			}),
			entry("Jobs at the same time", "adds or removes numbered copies of this runner", map[bool]string{true: "a just-in-time runner takes one job at a time"}[req.JIT], func() error {
				jobs, err := m.required("How many jobs at the same time (1 to "+strconv.Itoa(runners.MaxJobs)+")", "")
				if err != nil {
					return err
				}
				n, convErr := strconv.Atoi(jobs)
				if convErr != nil {
					return errors.New("enter a number")
				}
				plan, err := runners.PlanScale(name, n)
				if err != nil {
					return err
				}
				if err := m.apply("runner scale", []string{name, jobs}, m.withTokens(req, len(plan.Add) > 0 || plan.Rename != "", len(plan.Remove) > 0 || plan.Rename != "", change{canSkip: true})); err != nil {
					return err
				}
				return m.leftFor(name)
			}),
		)
		if req.JIT {
			items = append(items, entry("Serve just-in-time jobs", "registers a single-use runner per job; Ctrl-C stops", m.needAccount(), func() error {
				jobs, err := m.ask("How many jobs (0: until Ctrl-C)", "1")
				if err != nil {
					return err
				}
				return m.apply("runner jit", []string{name, "--jobs", jobs}, change{canSkip: true, note: "It runs here until the jobs are done or you press Ctrl-C."})
			}))
		}
		items = append(items, entry("Remove from this computer", "local cleanup; optionally unregister on GitHub", "", func() error {
			if err := m.remove(s); err != nil {
				return err
			}
			return m.leftFor(name)
		}))
		return items, nil
	})
}

// leftFor leaves the runner's menu when the runner no longer has that name.
func (m *manager) leftFor(name string) error {
	if _, err := m.find(name); err != nil {
		return errLeave
	}
	return nil
}

// withTokens asks for the one-hour tokens a change needs when no account is chosen.
func (m *manager) withTokens(r runners.Request, registration, removal bool, c change) change {
	if m.account != "" || (!registration && !removal) {
		return c
	}
	c.flags = []string{"--tokens-stdin"}
	c.note = "Without an account, copy a removal token from " + r.Target.URL() + "/settings/actions/runners (Remove on the runner); you'll paste it after the review."
	c.secret = "Removal token"
	if registration {
		c.note = "Without an account, copy a registration token from " + r.Target.SettingsURL() + "; you'll paste it after the review."
		c.secret = "Registration token"
	}
	if registration && removal {
		c.note = "Without an account, copy a registration token from " + r.Target.SettingsURL() + " and a removal token from " + r.Target.URL() + "/settings/actions/runners (Remove on the runner); you'll paste them after the review."
		c.secret2 = "Removal token"
	}
	return c
}

func (m *manager) editLabels(scope, target, id string, current []string) error {
	text, err := m.ask("Custom labels, comma-separated (replaces them; built-in labels stay)", strings.Join(current, ","))
	if err != nil {
		return err
	}
	return m.apply("runner labels", append([]string{scope, target, id}, splitList(text)...), change{})
}

func (m *manager) remove(s runners.Status) error {
	r := s.Record
	name := r.Request.Name
	if r.Request.Target == (runners.Target{}) {
		fmt.Fprintln(m.out, "Its record is damaged, so only its service and files can be removed.")
		return m.apply("runner remove", []string{name, "--force"}, change{ask: "Remove what is left of " + name + "?"})
	}
	unregister := false
	c := change{canSkip: true, ask: "Remove " + name + " from this computer?",
		anyway: "Remove it anyway? Steps that fail are skipped and listed, and the runner is no longer managed here."}
	if r.Registered && !legacy(r.Request.Target) {
		var err error
		if unregister, err = m.yesNo("Also remove it from GitHub (unregister)?", true); err != nil {
			return err
		}
	} else if legacy(r.Request.Target) {
		fmt.Fprintln(m.out, "Its registration is on a host this version doesn't contact; delete it on that host's runner settings page afterwards.")
	}
	args := []string{name}
	if unregister {
		args = append(args, "--unregister")
		if m.account == "" {
			fmt.Fprintln(m.out, "Without an account, unregistering needs a removal token from "+r.Request.Target.SettingsURL()+" (Remove on the runner); you'll paste it after the review.")
			c.secret = "Removal token"
			args = append(args, "--removal-token-stdin")
		}
	}
	if r.WorkspaceCreated {
		if ok, err := m.yesNo("Also delete the work folder setup created?", false); err != nil {
			return err
		} else if ok {
			args = append(args, "--delete-workspace")
		}
	}
	if r.UserCreated {
		if ok, err := m.yesNo("Also delete the user "+r.Request.User+" setup created (kept if another runner uses it)?", false); err != nil {
			return err
		} else if ok {
			args = append(args, "--delete-user")
		}
	}
	if unregister {
		c.ask = "Remove " + name + " from this computer and unregister it on GitHub?"
	}
	return m.apply("runner remove", args, c)
}

// ---- add, resume, clone, reconfigure ---------------------------------------

// request collects add settings; flags turns them into runner add flags.
type request struct {
	url, name, labels, group, user, existing, profile, workspace, docker, outbound string
	reads, writes, env                                                             []string
	cpus, memory                                                                   int // percent and MB
	jit, ephemeral, noUpdate, noBoot, token                                        bool
}

func (q request) flags() []string {
	f := []string{"--url", q.url}
	add := func(flag, value string) {
		if value != "" {
			f = append(f, flag, value)
		}
	}
	add("--name", q.name)
	add("--labels", q.labels)
	add("--group", q.group)
	add("--create-user", q.user)
	add("--existing-user", q.existing)
	add("--profile", q.profile)
	add("--workspace", q.workspace)
	add("--outbound", q.outbound)
	for _, v := range q.env {
		f = append(f, "--env", v)
	}
	if q.cpus != 0 {
		f = append(f, "--cpus", cpuText(q.cpus))
	}
	if q.memory != 0 {
		f = append(f, "--memory", strconv.Itoa(q.memory))
	}
	for _, p := range q.reads {
		f = append(f, "--read", p)
	}
	for _, p := range q.writes {
		f = append(f, "--write", p)
	}
	for _, b := range []struct {
		flag string
		on   bool
	}{{"--jit", q.jit}, {"--ephemeral", q.ephemeral}, {"--disable-update", q.noUpdate}, {"--no-start-at-boot", q.noBoot},
		{"--docker", q.docker != ""}, {"--docker-rootful", q.docker == "rootful"}, {"--registration-token-stdin", q.token}} {
		if b.on {
			f = append(f, b.flag)
		}
	}
	return f
}

func cpuText(percent int) string {
	return strconv.FormatFloat(float64(percent)/100, 'f', -1, 64)
}

func envPairs(env map[string]string) []string {
	var out []string
	for _, k := range slices.Sorted(maps.Keys(env)) {
		out = append(out, k+"="+env[k])
	}
	return out
}

func fromRequest(r runners.Request) request {
	q := request{url: r.Target.URL(), name: r.Name, labels: strings.Join(r.Labels, ","), group: r.Group, profile: r.Profile,
		workspace: r.Workspace, outbound: r.Outbound, jit: r.JIT, ephemeral: r.Ephemeral, noUpdate: r.DisableUpdate, noBoot: !r.StartAtBoot, env: envPairs(r.Env), cpus: r.CPUPercent, memory: r.MemoryMB}
	if r.CreateUser {
		q.user = r.User
	} else {
		q.existing = r.User
	}
	for _, g := range r.Folders {
		if g.Access == runners.ReadWrite {
			q.writes = append(q.writes, g.Path)
		} else {
			q.reads = append(q.reads, g.Path)
		}
	}
	if r.Docker {
		q.docker = map[bool]string{true: "rootful", false: "rootless"}[r.DockerRootful]
	}
	return q
}

// submit reviews and runs runner add; a pasted token is asked for after the review.
func (m *manager) submit(q request) error {
	c := change{ask: "Set up this runner?"}
	if q.token {
		c.note = "After you agree, paste a registration token from " + strings.TrimSuffix(q.url, "/") + "/settings/actions/runners/new (it lasts one hour)."
		c.secret = "Registration token"
	}
	args := q.flags()
	if q.token {
		saved := m.account
		m.account = "" // the token, not an account, registers it
		defer func() { m.account = saved }()
	}
	return m.apply("runner add", args, c)
}

func (m *manager) addRunner(url string) error {
	q := request{url: url}
	var scope string
	fmt.Fprintln(m.out, "\nAdd a runner. Enter keeps the default shown in brackets; :b goes back, :c cancels.")
	return steps(
		func() error { // credential
			if m.account == "" {
				fmt.Fprintln(m.out, "No saved account is chosen: you'll paste a registration token from GitHub.")
				q.token = true
				return nil
			}
			i, err := m.pick("Credential", []string{"Use the saved account " + m.login, "Paste a registration token from GitHub (no account needed)"})
			q.token = i == 1
			if q.token {
				q.jit = false // just-in-time registers through an account
			}
			return err
		},
		func() error { // target
			if url != "" {
				q.url = url
				return nil
			}
			if !q.token {
				i, err := m.pick("Target", []string{"Choose one of my repositories", "Choose one of my organizations", "Enter a URL"})
				if err != nil {
					return err
				}
				if i < 2 {
					kind := []string{"repos", "orgs"}[i]
					target, err := m.chooseTarget(kind)
					if err == nil {
						q.url = "https://github.com/" + target
						return nil
					}
					if !errors.Is(err, errBack) {
						return err
					}
					return errBack
				}
			}
			u, err := m.required("Repository or organization URL (https://github.com/OWNER[/REPO])", q.url)
			q.url = u
			return err
		},
		func() error { // runner settings
			t, err := runners.ParseTarget(q.url)
			if err != nil {
				fmt.Fprintln(m.out, "  "+err.Error())
				return errBack
			}
			scope = t.Scope
			if q.name, err = m.ask("Runner name (empty: this computer's name)", q.name); err != nil {
				return err
			}
			if q.labels, err = m.ask("Extra labels, comma-separated", q.labels); err != nil {
				return err
			}
			if scope == "org" {
				if q.group, err = m.ask("Runner group (empty: Default)", q.group); err != nil {
					return err
				}
			}
			return nil
		},
		func() error { // behavior
			var err error
			if !q.token {
				if q.jit, err = m.yesNo("Just-in-time: register a single-use runner for each job (no start at boot, not ephemeral)?", q.jit); err != nil {
					return err
				}
			}
			if !q.jit {
				boot, err := m.yesNo("Start when the computer starts?", !q.noBoot)
				if err != nil {
					return err
				}
				q.noBoot = !boot
				if q.ephemeral, err = m.yesNo("Ephemeral: take one job, then unregister?", q.ephemeral); err != nil {
					return err
				}
			}
			q.noUpdate, err = m.yesNo("Turn off the runner's automatic updates?", q.noUpdate)
			return err
		},
		func() error { // user and work folder
			i, err := m.pick("Run jobs as", []string{"A new dedicated non-admin user (recommended)", "An existing non-admin user"})
			if err != nil {
				return err
			}
			if i == 0 {
				q.existing = ""
				if q.user, err = m.ask("New user name (empty: ghr-RUNNERNAME)", q.user); err != nil {
					return err
				}
			} else {
				q.user = ""
				if q.existing, err = m.required("Existing user name", q.existing); err != nil {
					return err
				}
			}
			p, err := m.pick("Profile", []string{"Restricted: no login, SSH or sudo, sandboxed service (recommended)", "Standard: none of these limits"})
			if err != nil {
				return err
			}
			q.profile = []string{"restricted", "standard"}[p]
			if note, skip := defaultWorkspace(i == 0, q.profile, q.workspace, firstNonEmpty(q.name, defaultRunnerName())); skip {
				fmt.Fprintln(m.out, "  "+note)
				return nil
			}
			q.workspace, err = m.ask("Work folder (empty: the default under the manager's folder)", q.workspace)
			return err
		},
		func() error { // folders, Docker, network
			q.reads, q.writes = nil, nil
			for {
				path, err := m.ask("Extra folder the runner can use (empty: done)", "")
				if err != nil {
					return err
				}
				if path == "" {
					break
				}
				write, err := m.yesNo("  Read and write (no: read only)?", false)
				if err != nil {
					return err
				}
				if write {
					q.writes = append(q.writes, path)
				} else {
					q.reads = append(q.reads, path)
				}
			}
			options := []string{"No Docker", "Rootless Docker as the runner user (Linux)"}
			if q.profile == "standard" {
				options = append(options, "Rootful: add the user to the docker group (administrator-equivalent)")
			}
			d, err := m.pick("Docker for jobs", options)
			if err != nil {
				return err
			}
			q.docker = []string{"", "rootless", "rootful"}[d]
			web, err := m.yesNo("Only allow DNS, HTTP and HTTPS ports out, to any host (a port filter)?", q.outbound == "web")
			q.outbound = map[bool]string{true: "web"}[web]
			return err
		},
		func() error { return m.submit(q) },
	)
}

// chooseTarget lists the account's repositories or organizations to pick from.
func (m *manager) chooseTarget(kind string) (string, error) {
	var raw []map[string]any
	fmt.Fprintln(m.out, "Reading from GitHub…")
	if err := m.read(&raw, kind); err != nil {
		return "", err
	}
	key := map[string]string{"repos": "full_name", "orgs": "login"}[kind]
	var names []string
	for _, r := range raw {
		if s, ok := r[key].(string); ok {
			names = append(names, s)
		}
	}
	if len(names) == 0 {
		fmt.Fprintln(m.out, "  GitHub returned none for this account.")
		return "", errBack
	}
	i, err := m.pick(map[string]string{"repos": "Repository", "orgs": "Organization"}[kind], names)
	if err != nil {
		return "", err
	}
	return names[i], nil
}

// resume runs the same add again; setup continues from the failed step.
func (m *manager) resume(r runners.Request) error {
	q := fromRequest(r)
	if r.JIT && m.account == "" {
		return errors.New("a just-in-time runner registers through an account: choose one under Accounts")
	}
	q.token = m.account == "" && !r.JIT
	return m.submit(q)
}

func (m *manager) adopt() error {
	folder, err := m.required("Folder of the existing runner (it has .runner)", "")
	if err != nil {
		return err
	}
	args := []string{folder}
	user, err := m.ask("Run it as this existing non-admin user (empty: a new dedicated user)", "")
	if err != nil {
		return err
	}
	if user != "" {
		args = append(args, "--user", user)
	}
	p, err := m.pick("Profile", []string{"Restricted: no login, SSH or sudo, sandboxed service (recommended)", "Standard: none of these limits"})
	if err != nil {
		return err
	}
	args = append(args, "--profile", []string{"restricted", "standard"}[p])
	docker, err := m.yesNo("Let jobs use rootless Docker (Linux)?", false)
	if err != nil {
		return err
	}
	if docker {
		args = append(args, "--docker")
	}
	if m.account == "" {
		fmt.Fprintln(m.out, "No account is chosen: labels and the running-job check come from the folder only (offline).")
		args = append(args, "--offline")
	}
	return m.apply("runner adopt", args, change{canSkip: true, ask: "Adopt this runner?"})
}

func (m *manager) clone(r runners.Request) error {
	name, err := m.required("New runner name", "")
	if err != nil {
		return err
	}
	user, err := m.ask("Run the clone as this user (empty: follow the source's choice)", "")
	if err != nil {
		return err
	}
	args := []string{r.Name, "--name", name}
	if user != "" {
		args = append(args, "--user", user)
	}
	c := change{ask: "Set up the clone?"}
	if m.account == "" {
		if r.JIT {
			return errors.New("a just-in-time runner registers through an account: choose one under Accounts")
		}
		c.note = "After you agree, paste a registration token from " + r.Target.SettingsURL() + "/new."
		c.secret = "Registration token"
		args = append(args, "--registration-token-stdin")
	}
	return m.apply("runner clone", args, c)
}

func (m *manager) reconfigure(r runners.Request) error {
	fmt.Fprintln(m.out, "Enter keeps each current value.")
	args := []string{r.Name}
	labels, err := m.ask("Custom labels, comma-separated", strings.Join(r.Labels, ","))
	if err != nil {
		return err
	}
	if labels != strings.Join(r.Labels, ",") {
		args = append(args, "--labels", labels)
	}
	if r.Target.Scope == "org" {
		group, err := m.ask("Runner group", r.Group)
		if err != nil {
			return err
		}
		if group != r.Group {
			args = append(args, "--group", group)
		}
	}
	for _, setting := range []struct {
		question, flag string
		current        bool
	}{
		{"Start when the computer starts?", "--start-at-boot", r.StartAtBoot},
		{"Let jobs use Docker (off also drops rootful mode)?", "--docker", r.Docker},
	} {
		if setting.flag == "--start-at-boot" && r.JIT {
			continue
		}
		on, err := m.yesNo(setting.question, setting.current)
		if err != nil {
			return err
		}
		if on != setting.current {
			args = append(args, setting.flag+"="+strconv.FormatBool(on))
		}
	}
	web, err := m.yesNo("Only allow DNS, HTTP and HTTPS ports out?", r.Outbound == "web")
	if err != nil {
		return err
	}
	if web != (r.Outbound == "web") {
		args = append(args, "--outbound", map[bool]string{true: "web", false: "any"}[web])
	}
	var current []string
	for _, g := range r.Folders {
		current = append(current, string(g.Access)+" "+g.Path)
	}
	fmt.Fprintf(m.out, "Extra folders now: %s\n", firstNonEmpty(strings.Join(current, "; "), "none"))
	edit, err := m.yesNo("Replace the extra folder list?", false)
	if err != nil {
		return err
	}
	if edit {
		var any bool
		for {
			path, err := m.ask("Folder (empty: done)", "")
			if err != nil {
				return err
			}
			if path == "" {
				break
			}
			write, err := m.yesNo("  Read and write (no: read only)?", false)
			if err != nil {
				return err
			}
			args = append(args, map[bool]string{true: "--write", false: "--read"}[write], path)
			any = true
		}
		if !any {
			args = append(args, "--no-folders")
		}
	}
	fmt.Fprintf(m.out, "Variables for jobs now: %s\n", firstNonEmpty(strings.Join(envPairs(r.Env), "; "), "none"))
	if edit, err = m.yesNo("Replace the variables?", false); err != nil {
		return err
	}
	if edit {
		var pairs []string
		for {
			pair, err := m.ask("NAME=VALUE, such as HTTPS_PROXY=http://proxy:3128 (empty: done)", "")
			if err != nil {
				return err
			}
			if pair == "" {
				break
			}
			pairs = append(pairs, "--env", pair)
		}
		if len(pairs) == 0 {
			pairs = []string{"--no-env"}
		}
		args = append(args, pairs...)
	}
	if runtime.GOOS == "linux" {
		for _, limit := range []struct{ question, flag, current string }{
			{"Most processors, such as 1.5 (0: no limit)", "--cpus", cpuText(r.CPUPercent)},
			{"Most memory in MB (0: no limit)", "--memory", strconv.Itoa(r.MemoryMB)},
		} {
			value, err := m.ask(limit.question, limit.current)
			if err != nil {
				return err
			}
			if value != limit.current {
				args = append(args, limit.flag, value)
			}
		}
	}
	if len(args) == 1 {
		fmt.Fprintln(m.out, "Nothing to change.")
		return nil
	}
	return m.apply("runner reconfigure", args, change{canSkip: true})
}

// ---- runners on GitHub -----------------------------------------------------

func (m *manager) githubRunners() error {
	i, err := m.pick("Runners on GitHub: scope", []string{"Repository", "Organization"})
	if err != nil {
		return err
	}
	scope := []string{"repo", "org"}[i]
	kind := []string{"repos", "orgs"}[i]
	j, err := m.pick("Target", []string{"Choose from my " + map[string]string{"repo": "repositories", "org": "organizations"}[scope], "Enter it"})
	if err != nil {
		return err
	}
	var target string
	if j == 0 {
		target, err = m.chooseTarget(kind)
	} else {
		target, err = m.required(map[string]string{"repo": "OWNER/REPO", "org": "Organization login"}[scope], "")
	}
	if err != nil {
		return err
	}
	return m.menu("Runners on GitHub: "+target, func() ([]item, error) {
		var list []githubapi.Runner
		err := m.read(&list, "runners", scope, target)
		items := []item{{label: "Add a runner here", do: func() error { return m.addRunner("https://github.com/" + target) }}}
		if scope == "org" {
			items = append(items, item{label: "Runner groups and repository access", detail: "which repositories may use a group", do: func() error { return m.groupAccess(target) }})
		}
		for _, r := range list {
			r := r
			state := r.Status
			if r.Busy {
				state += ", busy"
			}
			items = append(items, item{label: r.Name, detail: r.OS + " · " + state, do: func() error { return m.remoteRunner(scope, target, r) }})
		}
		return items, err
	})
}

func (m *manager) remoteRunner(scope, target string, r githubapi.Runner) error {
	id := strconv.FormatInt(r.ID, 10)
	var labels []string
	for _, l := range r.Labels {
		if l.Type == "custom" {
			labels = append(labels, l.Name)
		}
	}
	notRepo, notOrg := "", ""
	if scope != "repo" {
		notRepo = "recent jobs are read per repository"
	} else {
		notOrg = "runner groups belong to organizations"
	}
	return m.menu("GitHub runner "+r.Name+" (ID "+id+")", func() ([]item, error) {
		return []item{
			{label: "Details", do: func() error { return m.show("runner inspect", scope, target, id) }},
			{label: "Recent jobs", why: notRepo, do: func() error { return m.show("runner jobs", target, r.Name) }},
			{label: "Edit labels", do: func() error { return m.editLabels(scope, target, id, labels) }},
			{label: "Move to a runner group", why: notOrg, do: func() error { return m.moveGroup(scope, target, id, true) }},
			{label: "Return to the default group", why: notOrg, do: func() error { return m.moveGroup(scope, target, id, false) }},
			{label: "Delete on GitHub", detail: "unregister only; nothing changes on the computer that runs it", do: func() error {
				err := m.apply("runner delete-remote", []string{scope, target, id}, change{
					note: fmt.Sprintf("Deletes %s (runner ID %s) from %s %s on GitHub. GitHub stops sending it jobs; its service, user and files stay where it runs. For a runner on this computer, use Remove under Runners on this computer instead.",
						r.Name, id, map[string]string{"repo": "repository", "org": "organization"}[scope], target),
					ask: "Delete " + r.Name + " on GitHub?"})
				if err == nil {
					return errLeave
				}
				return err
			}},
		}, nil
	})
}

func (m *manager) groupAccess(org string) error {
	var groups []githubapi.RunnerGroup
	if err := m.read(&groups, "groups list", "org", org); err != nil {
		return err
	}
	var names []string
	for _, g := range groups {
		names = append(names, fmt.Sprintf("%s (ID %d, %s access)", g.Name, g.ID, g.Visibility))
	}
	if len(names) == 0 {
		return errors.New("this organization has no runner groups")
	}
	i, err := m.pick("Runner group", names)
	if err != nil {
		return err
	}
	k, err := m.pick("Change", []string{"Let a repository use this group", "Stop a repository from using this group"})
	if err != nil {
		return err
	}
	repo, err := m.required("OWNER/REPO", "")
	if err != nil {
		return err
	}
	if groups[i].Visibility != "selected" {
		fmt.Fprintln(m.out, "Note: GitHub applies a repository list only to groups with selected-repository access.")
	}
	return m.apply([]string{"groups allow-repo", "groups deny-repo"}[k], []string{org, strconv.FormatInt(groups[i].ID, 10), repo}, change{})
}

func (m *manager) moveGroup(scope, target, id string, into bool) error {
	var groups []githubapi.RunnerGroup
	if err := m.read(&groups, "groups list", scope, target); err != nil {
		return err
	}
	var names []string
	for _, g := range groups {
		names = append(names, g.Name)
	}
	if len(names) == 0 {
		return errors.New("this organization has no runner groups")
	}
	title := "Move into group"
	if !into {
		title = "Remove from group"
	}
	i, err := m.pick(title, names)
	if err != nil {
		return err
	}
	path := "groups add-runner"
	if !into {
		path = "groups remove-runner"
	}
	return m.apply(path, []string{scope, target, strconv.FormatInt(groups[i].ID, 10), id}, change{})
}

// ---- accounts --------------------------------------------------------------

func (m *manager) accountMenu() error {
	return m.menu("Accounts", func() ([]item, error) {
		list := m.accounts()
		m.useAccount(list)
		var items []item
		for _, a := range list {
			a := a
			state := a.Method
			if a.ID == m.account {
				state += ", in use"
			}
			if a.Default {
				state += ", default"
			}
			items = append(items, item{label: a.name(), detail: state, do: func() error { return m.oneAccount(a) }})
		}
		return append(items,
			item{label: "Add a personal access token", do: func() error {
				return m.apply("account add", nil, change{note: "You'll paste the token next; it is hidden and kept in the OS vault.", ask: "Continue?"})
			}},
			item{label: "Connect a GitHub CLI session", do: m.connectGH},
			item{label: "Add a GitHub App installation", do: m.addApp},
			item{label: "Back up or restore account settings", do: m.profileBackup},
		), nil
	})
}

func (m *manager) oneAccount(a savedAccount) error {
	return m.menu("Account "+a.name(), func() ([]item, error) {
		appOnly := map[bool]string{false: "only for GitHub App accounts"}[a.Method == "app"]
		tokenOnly := map[bool]string{false: "only for token accounts"}[a.Method == "pat"]
		return []item{
			{label: "Use for this session", do: func() error {
				m.account, m.login = a.ID, a.Login
				fmt.Fprintln(m.out, "Using "+a.name()+".")
				return errLeave
			}},
			{label: "Make it the default", do: func() error { return m.apply("account default", []string{a.ID}, change{}) }},
			{label: "Verify", detail: "who it acts as", do: func() error { return m.as(a.ID, func() error { return m.show("account verify") }) }},
			{label: "Check access to a repository or organization", do: func() error {
				target, err := m.required("OWNER/REPO or organization", "")
				if err != nil {
					return err
				}
				args := []string{"org", target}
				if owner, repo, ok := strings.Cut(target, "/"); ok {
					args = []string{"repo", owner, repo}
				}
				return m.as(a.ID, func() error { return m.show("account check-access", args...) })
			}},
			{label: "Rename", do: func() error {
				name, err := m.required("Display name", a.DisplayName)
				if err != nil {
					return err
				}
				return m.apply("account rename", []string{a.ID, name}, change{})
			}},
			{label: "Replace its token", why: tokenOnly, do: func() error {
				return m.apply("account rotate", []string{a.ID}, change{ask: "Paste the new token next?"})
			}},
			{label: "Replace its App private key", why: appOnly, do: func() error {
				key, err := m.required("Path to the new private key (.pem)", "")
				if err != nil {
					return err
				}
				return m.apply("account rotate-app-key", []string{a.ID, "--key-file", key}, change{})
			}},
			{label: "Remove", detail: "and its vault credential", do: func() error {
				if err := m.apply("account remove", []string{a.ID}, change{ask: "Remove " + a.name() + "?"}); err != nil {
					return err
				}
				return errLeave
			}},
		}, nil
	})
}

// as runs fn with another account for --account.
func (m *manager) as(id string, fn func() error) error {
	saved := m.account
	m.account = id
	defer func() { m.account = saved }()
	return fn()
}

func (m *manager) connectGH() error {
	var sessions []struct {
		Login  string `json:"login"`
		Host   string `json:"host"`
		Active bool   `json:"active"`
	}
	if err := m.read(&sessions, "account gh-sessions"); err != nil {
		return err
	}
	var logins []string
	for _, s := range sessions {
		if s.Host == "" || s.Host == "github.com" {
			logins = append(logins, s.Login)
		}
	}
	if len(logins) == 0 {
		return errors.New("GitHub CLI has no github.com session here; run gh auth login first")
	}
	i, err := m.pick("GitHub CLI session", logins)
	if err != nil {
		return err
	}
	return m.apply("account connect-gh", []string{logins[i]}, change{})
}

func (m *manager) addApp() error {
	app, err := m.required("GitHub App ID", "")
	if err != nil {
		return err
	}
	key, err := m.required("Path to the App's private key (.pem); it moves to the OS vault", "")
	if err != nil {
		return err
	}
	if err := m.show("account app-installations", "--app-id", app, "--key-file", key); err != nil {
		return err
	}
	installation, err := m.ask("Installation ID (empty: the only one)", "")
	if err != nil {
		return err
	}
	args := []string{"--app-id", app, "--key-file", key}
	if installation != "" {
		args = append(args, "--installation", installation)
	}
	return m.apply("account add-app", args, change{})
}

func (m *manager) profileBackup() error {
	i, err := m.pick("Account settings", []string{"Back up account settings (encrypted)", "Restore account settings", "Re-encrypt the account database with a new key"})
	if err != nil {
		return err
	}
	if i == 2 {
		return m.apply("backup rotate-key", nil, change{})
	}
	file, err := m.required("File", "")
	if err != nil {
		return err
	}
	return m.apply([]string{"backup create", "backup restore"}[i], []string{file}, change{note: "You'll be asked for the backup passphrase."})
}

// ---- operations ------------------------------------------------------------

func (m *manager) operations() error {
	return m.menu("Operations", func() ([]item, error) {
		return []item{
			{label: "Health", detail: "memory, load, disks, services, alerts", do: func() error {
				if m.account != "" {
					return m.show("monitor", "--github")
				}
				return m.show("monitor")
			}},
			{label: "Preflight", detail: "check before adding a runner", do: func() error {
				url, err := m.required("Repository or organization URL", "")
				if err != nil {
					return err
				}
				ws, err := m.ask("Planned work folder (optional)", "")
				if err != nil {
					return err
				}
				args := []string{"--url", url}
				if ws != "" {
					args = append(args, "--workspace", ws)
				}
				return m.show("preflight", args...)
			}},
			{label: "Runner libraries", detail: "list missing runtime packages, then install", do: func() error {
				var check struct {
					Missing []string `json:"missing"`
				}
				if err := m.read(&check, "runner deps", "--dry-run"); err != nil {
					return err
				}
				if len(check.Missing) == 0 {
					fmt.Fprintln(m.out, "All runner libraries are present.")
					return nil
				}
				return m.apply("runner deps", nil, change{note: "Installs the packages that provide: " + strings.Join(check.Missing, ", ") + " (apt-get, from this computer's package sources).",
					ask: "Install them?"})
			}},
			{label: "Change several runners", detail: "start, stop, restart, boot, repair, update or remove together", do: m.bulk},
			{label: "Toolchains", detail: "Node.js, Python, Go, Java, .NET for runners", do: m.toolchains},
			{label: "Fleet file", detail: "export, plan and apply", do: m.fleet},
			{label: "Workflow runs", detail: "list, dispatch, cancel, re-run", why: m.needAccount(), do: m.workflows},
			{label: "Audit trail and roles", do: m.audit},
			{label: "Runner state backup", detail: "journals, roles and saved permissions (administrator)", do: func() error {
				i, err := m.pick("Runner state", []string{"Back up", "Restore missing journals"})
				if err != nil {
					return err
				}
				file, err := m.required("File", "")
				if err != nil {
					return err
				}
				return m.apply([]string{"backup runners", "backup restore-runners"}[i], []string{file}, change{note: "You'll be asked for the backup passphrase."})
			}},
			{label: "Runner packages", detail: "download or stage the verified official runner", do: func() error {
				i, err := m.pick("Runner package", []string{"Download and verify", "Stage into a private folder"})
				if err != nil {
					return err
				}
				dir, err := m.required("Folder", "")
				if err != nil {
					return err
				}
				return m.show([]string{"runner package download", "runner package stage"}[i], dir)
			}},
			{label: "Application updates", do: m.updates},
			{label: "Check this installation", detail: "local storage, vault and versions", do: func() error {
				if err := m.show("version"); err != nil {
					return err
				}
				if err := m.show("database check"); err != nil {
					return err
				}
				return m.show("doctor")
			}},
		}, nil
	})
}

func (m *manager) pickRunners() ([]string, error) {
	list, err := m.localStatus()
	if err != nil {
		return nil, err
	}
	var names []string
	for _, s := range list {
		if s.Record != nil {
			names = append(names, s.Record.Request.Name)
		}
	}
	if len(names) == 0 {
		return nil, errors.New("no runners are set up on this computer")
	}
	for i, n := range names {
		fmt.Fprintf(m.out, "%3d  %s\n", i+1, n)
	}
	answer, err := m.required("Runner numbers, comma-separated, or all", "all")
	if err != nil || answer == "all" {
		return names, err
	}
	var chosen []string
	for _, part := range splitList(answer) {
		n, convErr := strconv.Atoi(part)
		if convErr != nil || n < 1 || n > len(names) {
			return nil, fmt.Errorf("%q is not one of the numbers", part)
		}
		chosen = append(chosen, names[n-1])
	}
	return chosen, nil
}

func (m *manager) bulk() error {
	actions := []string{"start", "stop", "restart", "enable", "disable", "repair", "update", "remove"}
	i, err := m.pick("Action for several runners", actions)
	if err != nil {
		return err
	}
	names, err := m.pickRunners()
	if err != nil {
		return err
	}
	force, err := m.yesNo("Go ahead while a job is running (it is cancelled)?", false)
	if err != nil {
		return err
	}
	args := append([]string{actions[i]}, names...)
	if force {
		args = append(args, "--force")
	}
	if actions[i] == "remove" {
		for _, q := range []struct{ question, flag string }{
			{"Also remove them from GitHub (needs an account)?", "--unregister"}, {"Also delete the work folders setup created?", "--delete-workspace"},
			{"Also delete the users setup created?", "--delete-user"},
		} {
			if q.flag == "--unregister" && m.account == "" {
				continue
			}
			ok, err := m.yesNo(q.question, false)
			if err != nil {
				return err
			}
			if ok {
				args = append(args, q.flag)
			}
		}
	}
	return m.apply("runner bulk", args, change{note: "One authorization; each runner is checked and recorded on its own."})
}

func (m *manager) toolchains() error {
	return m.menu("Toolchains", func() ([]item, error) {
		withTool := func(path string, needVersion bool, extra ...string) func() error {
			return func() error {
				tools := []string{"node", "python", "go", "java", "dotnet"}
				i, err := m.pick("Tool", tools)
				if err != nil {
					return err
				}
				args := []string{tools[i]}
				if needVersion {
					v, err := m.required("Version or prefix (e.g. 22, lts, latest)", "")
					if err != nil {
						return err
					}
					args = append(args, v)
				}
				if path == "toolchain versions" {
					return m.show(path, args...)
				}
				names, err := m.pickRunners()
				if err != nil {
					return err
				}
				for _, n := range names {
					args = append(args, "--runner", n)
				}
				return m.apply(path, append(args, extra...), change{})
			}
		}
		return []item{
			{label: "What is installed", do: func() error { return m.show("toolchain list") }},
			{label: "Versions a publisher offers", do: withTool("toolchain versions", false)},
			{label: "Install a version", do: withTool("toolchain install", true)},
			{label: "Update to the newest allowed version", do: withTool("toolchain update", false)},
			{label: "Pin a version or prefix", do: withTool("toolchain pin", true)},
			{label: "Roll back the last update", do: withTool("toolchain rollback", false)},
			{label: "Repair a version", do: withTool("toolchain repair", true)},
			{label: "Remove a version", do: withTool("toolchain remove", true)},
		}, nil
	})
}

func (m *manager) fleet() error {
	i, err := m.pick("Fleet file", []string{"Export this computer's runners to a file", "Plan: what applying a file would change", "Apply a file"})
	if err != nil {
		return err
	}
	file, err := m.required("File", "")
	if err != nil {
		return err
	}
	switch i {
	case 0:
		out, err := m.action(m.stdin(), m.args("fleet export"))
		if err != nil {
			return err
		}
		if _, statErr := os.Stat(file); statErr == nil {
			if ok, err := m.yesNo(file+" exists. Replace it?", false); err != nil || !ok {
				fmt.Fprintln(m.out, "Nothing was changed.")
				return err
			}
		}
		if err := os.WriteFile(file, out, 0o600); err != nil {
			return err
		}
		fmt.Fprintln(m.out, "Saved "+file+".")
		return nil
	case 1:
		return m.show("fleet plan", file)
	}
	if err := m.show("fleet plan", file); err != nil {
		return err
	}
	return m.apply("fleet apply", []string{file}, change{canSkip: true, ask: "Apply this plan?"})
}

func (m *manager) workflows() error {
	repo, err := m.required("OWNER/REPO", "")
	if err != nil {
		return err
	}
	return m.menu("Workflow runs: "+repo, func() ([]item, error) {
		runID := func(path string, extra ...string) func() error {
			return func() error {
				id, err := m.required("Run ID", "")
				if err != nil {
					return err
				}
				return m.apply(path, append([]string{repo, id}, extra...), change{})
			}
		}
		return []item{
			{label: "Recent runs", do: func() error { return m.show("workflow runs", repo) }},
			{label: "Queued and running runs", do: func() error { return m.show("workflow runs", repo, "--status", "in_progress") }},
			{label: "Start a workflow (workflow_dispatch)", do: func() error {
				wf, err := m.required("Workflow file or ID", "")
				if err != nil {
					return err
				}
				ref, err := m.ask("Branch or tag", "main")
				if err != nil {
					return err
				}
				args := []string{repo, wf, "--ref", ref}
				for {
					in, err := m.ask("Input NAME=VALUE (empty: done)", "")
					if err != nil {
						return err
					}
					if in == "" {
						break
					}
					args = append(args, "--input", in)
				}
				return m.apply("workflow dispatch", args, change{})
			}},
			{label: "Cancel a run", do: runID("workflow cancel")},
			{label: "Re-run a run", do: runID("workflow rerun")},
			{label: "Re-run only failed jobs", do: runID("workflow rerun", "--failed")},
		}, nil
	})
}

func (m *manager) audit() error {
	return m.menu("Audit trail and roles", func() ([]item, error) {
		role := func(path string) func() error {
			return func() error {
				roles := []string{"admin", "operator", "auditor", "viewer"}
				i, err := m.pick("Role", roles)
				if err != nil {
					return err
				}
				k, err := m.pick("For", []string{"A user", "A group"})
				if err != nil {
					return err
				}
				who, err := m.required([]string{"OS user name", "OS group name"}[k], "")
				if err != nil {
					return err
				}
				return m.apply(path, []string{roles[i], []string{"--user", "--group"}[k], who}, change{})
			}
		}
		return []item{
			{label: "Newest audit entries", do: func() error { return m.show("audit list", "--limit", "50") }},
			{label: "Verify the audit trail", do: func() error { return m.show("audit verify") }},
			{label: "Export the audit trail", do: func() error {
				file, err := m.required("File", "")
				if err != nil {
					return err
				}
				return m.show("audit export", file)
			}},
			{label: "Roles granted", do: func() error { return m.show("access list") }},
			{label: "Grant a role", do: role("access grant")},
			{label: "Revoke a role", do: role("access revoke")},
		}, nil
	})
}

func (m *manager) updates() error {
	return m.menu("Application updates", func() ([]item, error) {
		return []item{
			{label: "Check for a newer release", do: func() error { return m.show("update check") }},
			{label: "Preferences", do: func() error { return m.show("update preferences") }},
			{label: "Set the release channel and check interval", do: func() error {
				var now struct {
					Channel string `json:"channel"`
					Hours   int    `json:"hours"`
				}
				if err := m.read(&now, "update preferences"); err != nil {
					return err
				}
				i, err := m.pick("Channel (now "+now.Channel+")", []string{"stable", "beta"})
				if err != nil {
					return err
				}
				hours, err := m.required("Desktop check interval in hours", strconv.Itoa(now.Hours))
				if err != nil {
					return err
				}
				return m.apply("update preferences set", []string{[]string{"stable", "beta"}[i], hours}, change{})
			}},
			{label: "Download and verify the CLI package", do: func() error {
				dir, err := m.required("Folder", "")
				if err != nil {
					return err
				}
				return m.show("update download", dir)
			}},
			{label: "Verify a downloaded file", do: func() error {
				file, err := m.required("File", "")
				if err != nil {
					return err
				}
				return m.show("update verify", file)
			}},
			{label: "Install the newest release", do: func() error {
				return m.apply("update install", nil, change{note: "Downloads, verifies the signed release and installs it over this version.", ask: "Install it?"})
			}},
		}, nil
	})
}
