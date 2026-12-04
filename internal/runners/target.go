// Package runners holds the runner setup and lifecycle logic shared by the CLI
// and the Desktop app. Host changes go through the privileged helper in this
// package; GitHub calls go through internal/githubapi.
package runners

import (
	"errors"
	"net/url"
	"regexp"
	"strings"
)

// Target is a GitHub resource a runner registers with.
type Target struct {
	Host  string `json:"host"`  // github.com or a GitHub Enterprise hostname
	Scope string `json:"scope"` // repo, org or enterprise
	Name  string `json:"name"`  // owner/repo, org or enterprise slug
}

var (
	segment  = regexp.MustCompile(`^[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}$`)
	hostname = regexp.MustCompile(`^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+$`)
)

func validSegment(s string) bool { return segment.MatchString(s) && s != "." && s != ".." }

// ParseTarget accepts the URL GitHub shows for a repository, organization or
// enterprise, e.g. https://github.com/OWNER/REPO, https://github.com/ORG or
// https://github.com/enterprises/NAME, on github.com or an Enterprise host.
func ParseTarget(raw string) (Target, error) {
	u, err := url.Parse(strings.TrimSpace(raw))
	if err != nil || u.Scheme != "https" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Port() != "" {
		return Target{}, errors.New("enter an https:// GitHub URL such as https://github.com/OWNER/REPO")
	}
	host := strings.ToLower(u.Hostname())
	if !hostname.MatchString(host) {
		return Target{}, errors.New("the URL has an invalid GitHub host name")
	}
	if host == "www.github.com" {
		host = "github.com"
	}
	parts := strings.Split(strings.Trim(u.Path, "/"), "/")
	for _, p := range parts {
		if !validSegment(p) {
			return Target{}, errors.New("the URL must point to a repository, organization or enterprise")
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
		return Target{}, errors.New("the URL must point to a repository, organization or enterprise")
	}
	return t, nil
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

// Valid reports whether the target is exactly what ParseTarget would build.
func (t Target) Valid() error {
	parsed, err := ParseTarget(t.URL())
	if err == nil && parsed != t {
		err = errors.New("invalid runner target")
	}
	return err
}
