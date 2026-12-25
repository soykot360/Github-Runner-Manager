package main

// ghrunner manager is a keyboard-driven front end in the terminal. It runs the
// same Cobra commands in-process, so every change takes the CLI's own path:
// validation, the --dry-run review, the privileged helper's OS authorization
// and the audit trail. The manager itself never elevates.

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/signal"
	"sort"
	"strconv"
	"strings"
	"sync/atomic"

	"github.com/spf13/cobra"
	"golang.org/x/term"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

// Navigation outcomes: back one level, leave the current task, leave the manager.
var (
	errBack   = errors.New("back")
	errCancel = errors.New("canceled")
	errQuit   = errors.New("quit")
	errLeave  = errors.New("leave") // an action finished this menu's subject, e.g. it was deleted
)

// executor runs one ghrunner command line. stdin is the terminal when the
// command may ask for authorization, a token or a passphrase.
type executor func(ctx context.Context, args []string, stdin io.Reader, stdout io.Writer) error

func runInProcess(ctx context.Context, args []string, stdin io.Reader, stdout io.Writer) error {
	root := command() // a fresh tree: flag values never leak from one action to the next
	root.SetArgs(args)
	root.SetIn(stdin)
	root.SetOut(stdout)
	root.SetErr(os.Stderr)
	return root.ExecuteContext(ctx)
}

type manager struct {
	in      *bufio.Reader
	tty     *os.File // the terminal handed to commands; nil in tests
	out     io.Writer
	run     executor
	account string // --account for every command; "" uses none
	login   string
	busy    atomic.Bool // an action or a hidden prompt owns Ctrl-C
}

func managerCommand() *cobra.Command {
	return &cobra.Command{Use: "manager", Short: "Manage accounts, runners and operations interactively in this terminal", Args: cobra.NoArgs,
		Long: `A menu-driven terminal interface for everyday work: accounts, adding runners,
runners on this computer and on GitHub, and operations. Type a number to choose,
/TEXT to search, b to go back and q to quit. In a question, Enter keeps the
default, :b goes back a step and :c cancels the task. Every change shows its
review first and runs the same command as the CLI; administrator approval is
asked for each change, never for the manager itself.`,
		RunE: func(cmd *cobra.Command, _ []string) error {
			if !term.IsTerminal(int(os.Stdin.Fd())) || !term.IsTerminal(int(os.Stdout.Fd())) {
				return invalid(errors.New("ghrunner manager needs an interactive terminal; scripts use the other ghrunner commands"))
			}
			if runners.Privileged() {
				return invalid(errors.New("run ghrunner manager as your regular user: each change asks for administrator approval on its own"))
			}
			m := &manager{in: bufio.NewReader(os.Stdin), tty: os.Stdin, out: os.Stdout, run: runInProcess}
			stop := m.trapInterrupt()
			defer stop()
			if err := m.home(); err != nil && !errors.Is(err, errQuit) {
				return err
			}
			fmt.Fprintln(m.out, "Bye.")
			return nil
		}}
}

// trapInterrupt: Ctrl-C cancels a running action (its own context sees it)
// and otherwise leaves the manager.
func (m *manager) trapInterrupt() func() {
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt)
	go func() {
		for range sig {
			if !m.busy.Load() {
				fmt.Fprintln(m.out, "\nBye.")
				os.Exit(130)
			}
		}
	}()
	return func() { signal.Stop(sig) }
}

// ---- input -----------------------------------------------------------------

func (m *manager) line() (string, error) {
	text, err := m.in.ReadString('\n')
	if err != nil && text == "" {
		return "", errQuit // end of input (Ctrl-D)
	}
	return strings.TrimSpace(text), nil
}

// ask returns the answer, or def for an empty line; :b and :c navigate.
func (m *manager) ask(question, def string) (string, error) {
	if def != "" {
		question += " [" + def + "]"
	}
	fmt.Fprint(m.out, question+": ")
	answer, err := m.line()
	switch {
	case err != nil:
		return "", err
	case answer == ":b":
		return "", errBack
	case answer == ":c":
		return "", errCancel
	case answer == "":
		return def, nil
	}
	return answer, nil
}

func (m *manager) required(question, def string) (string, error) {
	for {
		answer, err := m.ask(question, def)
		if err != nil || answer != "" {
			return answer, err
		}
		fmt.Fprintln(m.out, "  An answer is needed (:b back, :c cancel).")
	}
}

func (m *manager) yesNo(question string, def bool) (bool, error) {
	hint := "y/N"
	if def {
		hint = "Y/n"
	}
	for {
		answer, err := m.ask(question+" ("+hint+")", "")
		if err != nil {
			return false, err
		}
		switch strings.ToLower(answer) {
		case "":
			return def, nil
		case "y", "yes":
			return true, nil
		case "n", "no":
			return false, nil
		}
		fmt.Fprintln(m.out, "  Answer y or n.")
	}
}

// secret reads without echo. Ctrl-C is ignored here so the terminal never
// stays without echo; an empty answer cancels.
func (m *manager) secret(prompt string) (string, error) {
	fmt.Fprint(m.out, prompt+" (hidden; empty cancels): ")
	var value string
	if m.tty != nil {
		m.busy.Store(true)
		raw, err := term.ReadPassword(int(m.tty.Fd()))
		m.busy.Store(false)
		fmt.Fprintln(m.out)
		if err != nil {
			return "", errCancel
		}
		value = strings.TrimSpace(string(raw))
		clear(raw)
	} else {
		value, _ = m.line()
	}
	if value == "" {
		return "", errCancel
	}
	return value, nil
}

// ---- menus -----------------------------------------------------------------

type item struct {
	label  string
	detail string
	why    string // non-empty: not available here, and why
	do     func() error
}

const shown = 40

func (m *manager) header(title string) {
	who := "no account"
	if m.login != "" {
		who = "account " + m.login
	}
	fmt.Fprintf(m.out, "\n== %s · %s ==\n", title, who)
}

func matching(items []item, filter string) []int {
	var out []int
	needle := strings.ToLower(filter)
	for i, it := range items {
		if needle == "" || strings.Contains(strings.ToLower(it.label+" "+it.detail), needle) {
			out = append(out, i)
		}
	}
	return out
}

func (m *manager) list(items []item, visible []int) {
	for n, i := range visible {
		if n == shown {
			fmt.Fprintf(m.out, "   … %d more: type part of a name to narrow the list\n", len(visible)-shown)
			break
		}
		it := items[i]
		line := fmt.Sprintf("%3d  %s", n+1, it.label)
		if it.detail != "" {
			line += " — " + it.detail
		}
		if it.why != "" {
			line += " (unavailable)"
		}
		fmt.Fprintln(m.out, line)
	}
}

// choose shows items until one is picked (its index) or the person goes back.
func (m *manager) choose(title string, items []item, filter *string) (int, error) {
	for {
		m.header(title)
		visible := matching(items, *filter)
		if *filter != "" {
			fmt.Fprintf(m.out, "  search: %q (/ clears)\n", *filter)
		}
		if len(visible) == 0 {
			fmt.Fprintln(m.out, "  Nothing to show.")
		}
		m.list(items, visible)
		fmt.Fprint(m.out, "Number, /search, b back, q quit: ")
		answer, err := m.line()
		if err != nil {
			return 0, err
		}
		switch {
		case answer == "":
		case answer == "b" || answer == ":b":
			return 0, errBack
		case answer == "q" || answer == ":q":
			return 0, errQuit
		case strings.HasPrefix(answer, "/"):
			*filter = strings.TrimSpace(answer[1:])
		default:
			n, convErr := strconv.Atoi(answer)
			if convErr != nil {
				*filter = answer
				continue
			}
			if n < 1 || n > len(visible) || n > shown {
				fmt.Fprintln(m.out, "  No such number.")
				continue
			}
			i := visible[n-1]
			if items[i].why != "" {
				fmt.Fprintln(m.out, "  Unavailable: "+items[i].why)
				continue
			}
			return i, nil
		}
	}
}

// menu shows load's items, runs the chosen one and shows the menu again
// (reloaded) until the person goes back.
func (m *manager) menu(title string, load func() ([]item, error)) error {
	filter := ""
	for {
		items, err := load()
		if err != nil {
			m.problem(err)
			items = nil
		}
		i, err := m.choose(title, items, &filter)
		if err != nil {
			if errors.Is(err, errBack) {
				return nil
			}
			return err
		}
		if err := items[i].do(); err != nil && !errors.Is(err, errBack) {
			switch {
			case errors.Is(err, errLeave):
				return nil
			case errors.Is(err, errQuit):
				return err
			}
			if !errors.Is(err, errCancel) {
				m.problem(err)
			}
		}
	}
}

// pick chooses one of options by number or search.
func (m *manager) pick(title string, options []string) (int, error) {
	items := make([]item, len(options))
	for i, o := range options {
		items[i] = item{label: o}
	}
	filter := ""
	i, err := m.choose(title, items, &filter)
	if errors.Is(err, errQuit) {
		return 0, errCancel // q inside a question leaves the task, not the manager
	}
	return i, err
}

// steps runs a wizard; :b in a step goes back to the one before.
func steps(list ...func() error) error {
	for i := 0; i < len(list); {
		err := list[i]()
		switch {
		case errors.Is(err, errBack):
			if i == 0 {
				return errCancel
			}
			i--
		case err != nil:
			return err
		default:
			i++
		}
	}
	return nil
}

// ---- running commands ------------------------------------------------------

func (m *manager) args(path string, rest ...string) []string {
	args := strings.Fields(path)
	if m.account != "" {
		args = append(args, "--account", m.account)
	}
	return append(args, rest...)
}

func (m *manager) stdin() io.Reader {
	if m.tty != nil {
		return m.tty
	}
	return strings.NewReader("")
}

// read runs a command that changes nothing and decodes its JSON.
func (m *manager) read(v any, path string, rest ...string) error {
	var out bytes.Buffer
	if err := m.run(context.Background(), m.args(path, rest...), strings.NewReader(""), &out); err != nil {
		return err
	}
	return json.Unmarshal(out.Bytes(), v)
}

// action runs a command with the terminal, so it can ask for administrator
// approval or a passphrase; Ctrl-C cancels it. It returns its output.
func (m *manager) action(stdin io.Reader, args []string) ([]byte, error) {
	m.busy.Store(true)
	defer m.busy.Store(false) // runs after stop: a late Ctrl-C still reaches the action, not the exit
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()
	var out bytes.Buffer
	err := m.run(ctx, args, stdin, &out)
	return out.Bytes(), err
}

// show runs a command that only reports (it may still need authorization) and prints the result.
func (m *manager) show(path string, rest ...string) error {
	out, err := m.action(m.stdin(), m.args(path, rest...))
	if err != nil {
		return err
	}
	m.render(out)
	return nil
}

// flagsOf tells whether a command has --dry-run and --yes.
func flagsOf(path string) (dry, yes, wait bool) {
	c, _, err := command().Find(strings.Fields(path))
	if err != nil {
		return false, false, false
	}
	return c.Flags().Lookup("dry-run") != nil, c.Flags().Lookup("yes") != nil, c.Flags().Lookup("wait") != nil
}

type change struct {
	note    string   // shown after the review
	ask     string   // the question; default "Apply this change?"
	secret  string   // asked hidden after the person agrees, and passed on standard input (a --…-stdin flag)
	canSkip bool     // a running job can be cancelled with --force
	flags   []string // added after the review, for the run itself
	secret2 string   // asked after secret and passed on the next line
	anyway  string   // asked after a failure: what --force goes on without
}

// apply reviews a change, asks, and then runs it.
func (m *manager) apply(path string, rest []string, c change) error {
	args := m.args(path, rest...)
	dry, yes, wait := flagsOf(path)
	busy := false
	if dry {
		var out bytes.Buffer
		if err := m.run(context.Background(), append(append([]string{}, args...), "--dry-run"), strings.NewReader(""), &out); err != nil {
			return err
		}
		fmt.Fprintln(m.out, "Review:")
		busy = m.render(out.Bytes())
	} else {
		fmt.Fprintln(m.out, "This runs: ghrunner "+strings.Join(redactArgs(args), " "))
	}
	if c.note != "" {
		fmt.Fprintln(m.out, c.note)
	}
	if busy && c.canSkip {
		flag, err := m.jobChoice("A job is running, or may be.", wait)
		if err != nil || flag == "" {
			fmt.Fprintln(m.out, "Nothing was changed.")
			return err
		}
		args = append(args, flag)
	}
	question := c.ask
	if question == "" {
		question = "Apply this change?"
	}
	ok, err := m.yesNo(question, false)
	if err != nil || !ok {
		fmt.Fprintln(m.out, "Nothing was changed.")
		return err
	}
	if yes {
		args = append(args, "--yes")
	}
	args = append(args, c.flags...)
	forced := busy && c.canSkip
	for {
		stdin := m.stdin()
		if c.secret != "" {
			value, err := m.secret(c.secret)
			if err != nil {
				fmt.Fprintln(m.out, "Nothing was changed.")
				return err
			}
			second := ""
			if c.secret2 != "" {
				if second, err = m.secret(c.secret2); err != nil {
					fmt.Fprintln(m.out, "Nothing was changed.")
					return err
				}
				second += "\n"
			}
			stdin = strings.NewReader(value + "\n" + second)
		}
		fmt.Fprintln(m.out, "Working… (Ctrl-C stops after the current step)")
		out, err := m.action(stdin, args)
		if err == nil {
			m.render(out)
			fmt.Fprintln(m.out, "Done.")
			return nil
		}
		// Some reviews can't see a running job (reconfigure, adopt, fleet apply); the command refuses, and asking here avoids a dead end.
		if forced || !c.canSkip {
			return err
		}
		refused := strings.Contains(err.Error(), "force")
		question := ""
		switch {
		case refused:
			fmt.Fprintln(m.out, "Refused: "+err.Error())
		case c.anyway != "":
			m.problem(err)
			question = c.anyway
		default:
			return err
		}
		flag := ""
		var askErr error
		if question == "" {
			flag, askErr = m.jobChoice("A job is in the way.", wait)
		} else if ok, err := m.yesNo(question, false); err != nil {
			askErr = err
		} else if ok {
			flag = "--force"
		}
		if askErr != nil || flag == "" {
			if refused {
				fmt.Fprintln(m.out, "Nothing was changed.")
			}
			return askErr
		}
		args, forced = append(args, flag), true
	}
}

// jobChoice asks what to do about a running job: "" leaves everything as it is.
func (m *manager) jobChoice(what string, wait bool) (string, error) {
	if wait {
		ok, err := m.yesNo(what+" Wait until it finishes, then go ahead?", true)
		if err != nil {
			return "", err
		}
		if ok {
			return "--wait", nil
		}
	}
	ok, err := m.yesNo(what+" Cancel the job and go ahead?", false)
	if err != nil || !ok {
		return "", err
	}
	return "--force", nil
}

func redactArgs(args []string) []string {
	out := append([]string{}, args...)
	for i := range out {
		if strings.Contains(strings.ToLower(out[i]), "token=") || strings.Contains(strings.ToLower(out[i]), "passphrase=") {
			out[i] = "…"
		}
	}
	return out
}

func (m *manager) problem(err error) {
	var coded *exitError
	switch {
	case errors.As(err, &coded) && coded.code == 3:
		fmt.Fprintln(m.out, "Stopped partway: "+err.Error()+"\n  Steps already done are kept. Choose the same action again to continue, or remove the runner to undo them.")
	case errors.As(err, &coded) && coded.code == 2:
		fmt.Fprintln(m.out, "Nothing was changed: "+err.Error())
	case errors.Is(err, context.Canceled):
		fmt.Fprintln(m.out, "Stopped. Steps already done are kept; choose the same action again to continue.")
	default:
		fmt.Fprintln(m.out, "Failed: "+err.Error())
	}
}

// render prints a command's JSON for people and reports whether a review
// says a job is running.
func (m *manager) render(data []byte) (busy bool) {
	data = bytes.TrimSpace(data)
	if len(data) == 0 {
		return false
	}
	var v any
	if json.Unmarshal(data, &v) != nil {
		fmt.Fprintln(m.out, string(data)) // logs and other text
		return false
	}
	obj, _ := v.(map[string]any)
	if review, ok := obj["review"].([]any); ok {
		for _, entry := range review {
			e, _ := entry.(map[string]any)
			title, detail := fmt.Sprint(e["title"]), fmt.Sprint(e["detail"])
			fmt.Fprintf(m.out, "  %s: %s\n", title, detail)
			if risk, ok := e["risk"].(string); ok && risk != "" {
				fmt.Fprintf(m.out, "    ! %s\n", risk)
			}
			if risk, _ := e["risk"].(string); title == "Running job" && strings.Contains(risk, "--force") {
				busy = true // a job is running or its state is unknown
			}
		}
		if s, ok := obj["supported"].(bool); ok && !s {
			fmt.Fprintf(m.out, "  Not supported here: %v\n", obj["reason"])
		}
		return busy
	}
	if cur, ok := obj["current"].(map[string]any); ok {
		next, _ := obj["new"].(map[string]any)
		changed := false
		for _, k := range sortedKeys(next) {
			a, _ := json.Marshal(cur[k])
			b, _ := json.Marshal(next[k])
			if !bytes.Equal(a, b) {
				fmt.Fprintf(m.out, "  %s: %s → %s\n", k, a, b)
				changed = true
			}
		}
		if !changed {
			fmt.Fprintln(m.out, "  No change.")
		}
		return false
	}
	if _, ok := obj["command"]; ok && obj["result"] != nil {
		args, _ := json.Marshal(obj["arguments"])
		opts, _ := json.Marshal(obj["options"])
		fmt.Fprintf(m.out, "  Sends %v %s %s\n", obj["command"], args, opts)
		return false
	}
	m.printValue("", v)
	return false
}

func sortedKeys(v map[string]any) []string {
	keys := make([]string, 0, len(v))
	for k := range v {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	return keys
}

func (m *manager) printValue(indent string, v any) {
	switch t := v.(type) {
	case map[string]any:
		for _, k := range sortedKeys(t) {
			switch t[k].(type) {
			case map[string]any, []any:
				b, _ := json.Marshal(t[k])
				fmt.Fprintf(m.out, "%s%s: %s\n", indent, k, clip(string(b)))
			default:
				fmt.Fprintf(m.out, "%s%s: %v\n", indent, k, t[k])
			}
		}
	case []any:
		if len(t) == 0 {
			fmt.Fprintln(m.out, indent+"(none)")
		}
		for _, e := range t {
			if obj, ok := e.(map[string]any); ok {
				var parts []string
				for _, k := range sortedKeys(obj) {
					switch obj[k].(type) {
					case map[string]any, []any, nil:
					default:
						parts = append(parts, fmt.Sprintf("%s=%v", k, obj[k]))
					}
				}
				fmt.Fprintln(m.out, indent+"- "+strings.Join(parts, ", "))
			} else {
				fmt.Fprintf(m.out, "%s- %v\n", indent, e)
			}
		}
	default:
		fmt.Fprintf(m.out, "%s%v\n", indent, t)
	}
}

func clip(s string) string {
	if len(s) > 300 {
		return s[:300] + "…"
	}
	return s
}
