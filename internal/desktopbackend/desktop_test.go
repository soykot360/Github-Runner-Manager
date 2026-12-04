package desktopbackend

import (
	"testing"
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
