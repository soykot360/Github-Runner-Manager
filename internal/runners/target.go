// Package runners holds the runner setup and lifecycle logic shared by the CLI
// and the Desktop app. Host changes go through the privileged helper in this
// package; GitHub calls go through internal/githubapi.
package runners

import (
	"errors"
	"fmt"
	"net/url"
	"regexp"
	"strings"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

// Target is a GitHub resource a runner registers with: a repository or an
// organization on github.com. Records from versions that also managed
// enterprises and GitHub Enterprise hosts keep their original host and scope,
// so Supported can refuse them instead of sending them to github.com.
type Target struct {
	Host  string `json:"host"`  // github.com; another host only in legacy records
	Scope string `json:"scope"` // repo or org; enterprise only in legacy records
	Name  string `json:"name"`  // owner/repo or org
}

var segment = regexp.MustCompile(`^[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}$`)

func validSegment(s string) bool { return segment.MatchString(s) && s != "." && s != ".." }

// ParseTarget accepts the URL GitHub shows for a repository or organization,
// e.g. https://github.com/OWNER/REPO or https://github.com/ORG.
func ParseTarget(raw string) (Target, error) {
	t, err := parseTarget(raw)
	if err == nil {
		err = t.Supported()
	}
	return t, err
}

// parseTarget also recognises the enterprise URLs and Enterprise hosts that
// older versions saved, so their records stay readable.
func parseTarget(raw string) (Target, error) {
	u, err := url.Parse(strings.TrimSpace(raw))
	if err != nil || u.Scheme != "https" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Port() != "" {
		return Target{}, errors.New("enter an https:// GitHub URL such as https://github.com/OWNER/REPO")
	}
	host := strings.ToLower(u.Hostname())
	if host == "www.github.com" {
		host = "github.com"
	}
	if host != "github.com" && !githubapi.LegacyHost(host) {
		return Target{}, errors.New("the URL has an invalid GitHub host name")
	}
	parts := strings.Split(strings.Trim(u.Path, "/"), "/")
	for _, p := range parts {
		if !validSegment(p) {
			return Target{}, errors.New("the URL must point to a repository or organization")
		}
	}
	t := Target{Host: host}
	switch {
	case len(parts) == 2 && parts[0] == "enterprises":
		t.Scope, t.Name = "enterprise", parts[1]
	case len(parts) == 2:
		t.Scope, t.Name = "repo", parts[0]+"/"+strings.TrimSuffix(parts[1], ".git")
	case len(parts) == 1:
		t.Scope, t.Name = "org", parts[0]
	default:
		return Target{}, errors.New("the URL must point to a repository or organization")
	}
	return t, nil
}

// Supported explains why a target cannot be managed: an enterprise, or a
// GitHub Enterprise Server or GHE.com host saved by an older version. Such a
// runner keeps working; only changes that would contact GitHub are refused.
func (t Target) Supported() error {
	switch {
	case t.Host != "github.com":
		return fmt.Errorf("%s: %w", t.URL(), githubapi.RemovedHost(t.Host))
	case t.Scope == "enterprise":
		return fmt.Errorf("%s is an enterprise runner target; GitHub Runner Manager now manages repository and organization runners on github.com only (see docs/migration.md)", t.URL())
	}
	return nil
}

// URL is the value the upstream runner expects for --url.
func (t Target) URL() string {
	if t.Scope == "enterprise" {
		return "https://" + t.Host + "/enterprises/" + t.Name
	}
	return "https://" + t.Host + "/" + t.Name
}

// SettingsURL opens the page where GitHub shows a registration token.
func (t Target) SettingsURL() string {
	if t.Scope == "org" {
		return "https://" + t.Host + "/organizations/" + t.Name + "/settings/actions/runners/new"
	}
	return t.URL() + "/settings/actions/runners/new"
}

// Valid reports whether the target is exactly what parsing its URL would
// build. Legacy targets are valid records; Supported decides if they are usable.
func (t Target) Valid() error {
	parsed, err := parseTarget(t.URL())
	if err == nil && parsed != t {
		err = errors.New("invalid runner target")
	}
	return err
}
