package accounts

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/noconsole"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
)

type CLISession struct {
	Host   string `json:"host"`
	Login  string `json:"login"`
	State  string `json:"state"`
	Active bool   `json:"active"`
}

var dnsLabel = regexp.MustCompile(`^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$`)
var cliLogin = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9_-]{0,99}$`)

func validCLISelection(host, login string) bool {
	if len(host) > 253 || !strings.Contains(host, ".") || net.ParseIP(host) != nil || !cliLogin.MatchString(login) {
		return false
	}
	for _, label := range strings.Split(host, ".") {
		if !dnsLabel.MatchString(label) {
			return false
		}
	}
	return true
}

func ghExecutable() (string, error) {
	path, err := exec.LookPath("gh")
	if err == nil {
		return path, nil
	}
	if errors.Is(err, exec.ErrDot) {
		return "", errors.New("GitHub CLI resolves to the working directory. Install gh in an application directory")
	}
	if runtime.GOOS == "darwin" {
		for _, directory := range []string{"/opt/homebrew/bin", "/usr/local/bin"} {
			if found, err := exec.LookPath(filepath.Join(directory, "gh")); err == nil {
				return found, nil
			}
		}
	}
	return "", errors.New("GitHub CLI is unavailable. Install GitHub CLI or connect with a personal access token")
}

type limitedOutput struct {
	buffer bytes.Buffer
	limit  int
}

func (w *limitedOutput) Write(p []byte) (int, error) {
	if len(p) > w.limit-w.buffer.Len() {
		return 0, errors.New("GitHub CLI output exceeded the expected size")
	}
	return w.buffer.Write(p)
}

func runGH(ctx context.Context, limit int, args ...string) ([]byte, error) {
	path, err := ghExecutable()
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, 25*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, path, args...)
	noconsole.Hide(cmd)
	cmd.Env = append(slices.DeleteFunc(os.Environ(), func(entry string) bool {
		key, _, _ := strings.Cut(entry, "=")
		return slices.Contains([]string{"GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN",
			"GH_HOST", "GH_REPO", "GH_DEBUG", "DEBUG", "GH_PROMPT_DISABLED", "GH_NO_UPDATE_NOTIFIER"}, strings.ToUpper(key))
	}), "GH_PROMPT_DISABLED=1", "GH_NO_UPDATE_NOTIFIER=1")
	cmd.WaitDelay = 2 * time.Second
	out := limitedOutput{limit: limit}
	cmd.Stdout = &out
	if err := cmd.Run(); err != nil {
		clear(out.buffer.Bytes())
		if ctx.Err() != nil {
			return nil, errors.New("GitHub CLI did not respond in time")
		}
		return nil, errors.New("GitHub CLI could not use the saved session. Check gh auth status or sign in again with gh auth login")
	}
	return out.buffer.Bytes(), nil
}

func CLISessions(ctx context.Context) ([]CLISession, error) {
	raw, err := runGH(ctx, 256<<10, "auth", "status", "--no-refresh", "--json", "hosts", "--jq",
		".hosts | to_entries | map(.value | map({host,login,state,active})) | add // []")
	if err != nil {
		return nil, err
	}
	var list []CLISession
	if err := json.Unmarshal(raw, &list); err != nil {
		return nil, errors.New("GitHub CLI returned an unreadable account list. Update GitHub CLI and retry")
	}
	return slices.DeleteFunc(list, func(session CLISession) bool {
		return session.Host != "github.com" || !validCLISelection(session.Host, session.Login)
	}), nil
}

func cliClient(ctx context.Context, login string) (*githubapi.Client, error) {
	if !validCLISelection("github.com", login) {
		return nil, errors.New("select a github.com account from GitHub CLI")
	}
	raw, err := runGH(ctx, 2600, "auth", "token", "--hostname", "github.com", "--user", login, "--no-refresh")
	if err != nil {
		return nil, err
	}
	defer clear(raw)
	return githubapi.New(string(bytes.TrimSpace(raw)))
}

// AddCLI saves a github.com GitHub CLI session; the token stays with GitHub CLI.
func (p *Profiles) AddCLI(ctx context.Context, login string) (state.Account, error) {
	client, err := cliClient(ctx, login)
	if err != nil {
		return state.Account{}, err
	}
	var user githubapi.User
	if err := client.Get(ctx, "/user", &user); err != nil {
		return state.Account{}, err
	}
	if user.ID <= 0 || !strings.EqualFold(user.Login, login) {
		return state.Account{}, errors.New("GitHub CLI returned a different account. Check gh auth status and retry")
	}
	profiles, err := p.List()
	if err != nil {
		return state.Account{}, err
	}
	for _, account := range profiles {
		if account.Host == "github.com" && account.Method == "gh" && account.GitHubID == user.ID {
			return account, nil
		}
	}
	id, err := uuid.NewRandom()
	if err != nil {
		return state.Account{}, err
	}
	account := state.Account{ID: id.String(), Login: user.Login, GitHubID: user.ID, Host: "github.com", Method: "gh"}
	if err := p.db.AddAccount(account); err != nil {
		return state.Account{}, err
	}
	return account, nil
}
