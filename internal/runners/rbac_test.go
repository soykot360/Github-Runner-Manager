//go:build linux || darwin

package runners

import (
	"context"
	"os"
	"os/user"
	"strconv"
	"strings"
	"testing"
)

func TestRolesScopeHelperOperations(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	other := os.Getuid() + 1000 // the runner belongs to someone else
	if _, err := Install(context.Background(), h, req, token, other, nil); err != nil {
		t.Fatal(err)
	}
	me := os.Getuid()
	stop := HelperRequest{Version: helperProtocol, Op: "control", Name: req.Name, Action: "stop"}
	if res := Dispatch(context.Background(), h, stop, me, nil); !strings.Contains(res.Error, "belongs to another user") {
		t.Fatalf("without a role, other people's runners stay out of reach: %q", res.Error)
	}
	if res := Dispatch(context.Background(), h, HelperRequest{Op: "audit", Action: "list"}, me, nil); !strings.Contains(res.Error, "role does not allow audit") {
		t.Fatalf("the audit trail needs a role or administrator rights: %q", res.Error)
	}

	u, _ := user.Current()
	g, _ := user.LookupGroupId(u.Gid)
	if err := savePolicy(accessPolicy{Grants: []AccessGrant{{Role: RoleAuditor, Kind: "group", Name: g.Name, ID: g.Gid}}}); err != nil {
		t.Fatal(err)
	}
	if res := Dispatch(context.Background(), h, HelperRequest{Op: "audit", Action: "verify"}, me, nil); res.Error != "" {
		t.Fatalf("an auditor reads the trail: %q", res.Error)
	}
	if res := Dispatch(context.Background(), h, stop, me, nil); !strings.Contains(res.Error, "belongs to another user") {
		t.Fatalf("an auditor cannot stop other people's runners: %q", res.Error)
	}

	if err := savePolicy(accessPolicy{Grants: []AccessGrant{{Role: RoleOperator, Kind: "user", Name: u.Username, ID: strconv.Itoa(me)}}}); err != nil {
		t.Fatal(err)
	}
	if res := Dispatch(context.Background(), h, stop, me, nil); res.Error != "" {
		t.Fatalf("an operator stops any runner: %q", res.Error)
	}
	rm := HelperRequest{Op: "remove", Name: req.Name, Remove: &RemoveOptions{}}
	if res := Dispatch(context.Background(), h, rm, me, nil); !strings.Contains(res.Error, "belongs to another user") {
		t.Fatalf("an operator cannot remove other people's runners: %q", res.Error)
	}
	if res := Dispatch(context.Background(), h, HelperRequest{Op: "access", Action: "grant", Role: RoleAdmin, Kind: "user", Name: u.Username}, me, nil); !strings.Contains(res.Error, "role does not allow access") {
		t.Fatalf("an operator cannot grant roles: %q", res.Error)
	}
	entries, _ := ReadAudit(0)
	last := entries[len(entries)-1]
	if last.Op != "access" || last.Result != "failed" || last.ActorID != strconv.Itoa(me) {
		t.Fatalf("refusals are audited with the real requester: %+v", last)
	}
}

func TestSudoersRules(t *testing.T) {
	grants := []AccessGrant{{Role: RoleOperator, Kind: "group", ID: "1500"}, {Role: RoleViewer, Kind: "user", ID: "1600"}, {Role: RoleAuditor, Kind: "user", ID: "1700"}}
	got := sudoersRules(grants, "/Applications/GitHub Runner Manager.app/Contents/MacOS/ghrunner")
	for _, want := range []string{`%#1500 ALL=(root) /Applications/GitHub\ Runner\ Manager.app/Contents/MacOS/ghrunner helper --socket *`, "#1700 ALL=(root)"} {
		if !strings.Contains(got, want) {
			t.Errorf("missing %q in:\n%s", want, got)
		}
	}
	if strings.Contains(got, "#1600") {
		t.Error("viewers never need the helper")
	}
	if sudoersRules(grants[1:2], "/usr/bin/ghrunner") != "" {
		t.Error("viewers alone need no rule")
	}
}

func TestBatchAuthorizesEachOperation(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, os.Getuid()+1000, nil); err != nil {
		t.Fatal(err)
	}
	mine := req
	mine.Name, mine.User = "mine-01", "ghr-mine-01"
	if _, err := Install(context.Background(), h, mine, token, os.Getuid(), nil); err != nil {
		t.Fatal(err)
	}
	batch := HelperRequest{Version: helperProtocol, Op: "batch", Batch: []HelperRequest{
		{Op: "control", Name: mine.Name, Action: "stop"},
		{Op: "control", Name: req.Name, Action: "stop"},
	}}
	nested := batch
	nested.Batch = append(nested.Batch, HelperRequest{Op: "batch"})
	if res := Dispatch(context.Background(), h, nested, os.Getuid(), nil); !strings.Contains(res.Error, "nothing was changed") || len(res.Results) != 0 {
		t.Fatalf("a nested batch is refused before anything runs: %+v", res)
	}
	res := Dispatch(context.Background(), h, batch, os.Getuid(), nil)
	if len(res.Results) != 2 || res.Results[0].Error != "" || !strings.Contains(res.Results[1].Error, "another user") {
		t.Fatalf("each operation is authorized on its own, nesting refused: %+v", res)
	}
	entries, _ := ReadAudit(0)
	if n := len(entries); n < 2 || entries[n-1].Result != "failed" || entries[n-2].Result != "ok" {
		t.Fatalf("each operation is audited: %+v", entries)
	}
}
