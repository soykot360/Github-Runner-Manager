package desktopbackend

import (
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
)

func TestInventoryEndpoint(t *testing.T) {
	for _, tc := range []struct {
		kind, scope, target, path string
	}{
		{kind: "repositories", path: "/user/repos"},
		{kind: "organizations", path: "/user/orgs"},
		{kind: "runners", scope: "repo", target: "team/operations", path: "/repos/team/operations/actions/runners"},
		{kind: "runners", scope: "org", target: "team", path: "/orgs/team/actions/runners"},
		{kind: "runners", scope: "org", target: "../user"},
		{kind: "/user"},
	} {
		path, err := inventoryEndpoint(tc.kind, tc.scope, tc.target)
		if path != tc.path || (err != nil) != (tc.path == "") {
			t.Errorf("%s: unexpected endpoint %q, %v", tc.kind, path, err)
		}
	}
}

func TestReviewedUpdate(t *testing.T) {
	verified := appupdate.Result{
		Status: "available", Version: "1.2.3", Source: "reviewed-commit",
		Artifact: &appupdate.Artifact{SHA256: "reviewed-digest"},
	}
	for _, tc := range []struct {
		name, version, source, digest string
		want                          bool
	}{
		{"exact", "1.2.3", "reviewed-commit", "reviewed-digest", true},
		{"new release", "1.2.4", "reviewed-commit", "reviewed-digest", false},
		{"changed commit", "1.2.3", "different-commit", "reviewed-digest", false},
		{"changed package", "1.2.3", "reviewed-commit", "different-digest", false},
		{"missing review", "", "", "", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := matchesReviewedUpdate(verified, tc.version, tc.source, tc.digest); got != tc.want {
				t.Errorf("matchesReviewedUpdate = %t, want %t", got, tc.want)
			}
		})
	}
}
