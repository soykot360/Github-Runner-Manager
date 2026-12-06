//go:build linux || darwin

package runners

import (
	"bytes"
	"encoding/json"
	"os"
	"strings"
	"testing"
)

func TestAuditChainDetectsTampering(t *testing.T) {
	setupBase(t)
	for i, op := range []string{"install", "control", "logs", "remove"} {
		res := HelperResult{}
		if i == 3 {
			res.Error = "boom"
		}
		if err := recordAudit(HelperRequest{Op: op, Name: "r1", Action: "stop", Request: &Request{Name: "r1", User: "u"}}, os.Getuid(), res); err != nil {
			t.Fatal(err)
		}
	}
	entries, err := ReadAudit(0)
	if err != nil || len(entries) != 3 {
		t.Fatalf("reads are not audited, changes are: %d entries, %v", len(entries), err)
	}
	if entries[2].Result != "failed" || entries[1].Detail != "stop" || entries[0].Seq != 1 || entries[1].Prev != entries[0].Hash {
		t.Fatalf("unexpected entries %+v", entries)
	}
	r, _ := VerifyAudit()
	if !r.OK || r.Entries != 3 || r.Head != entries[2].Hash {
		t.Fatalf("intact log failed verification: %+v", r)
	}
	var exported bytes.Buffer
	if err := ExportAudit(&exported); err != nil || strings.Count(exported.String(), "\n") != 3 {
		t.Fatalf("export: %v %q", err, exported.String())
	}

	data, _ := os.ReadFile(auditFile())
	lines := strings.Split(strings.TrimSpace(string(data)), "\n")
	var e AuditEntry
	_ = json.Unmarshal([]byte(lines[1]), &e)
	e.Detail = "start"
	edited, _ := json.Marshal(e)
	lines[1] = string(edited)
	_ = os.WriteFile(auditFile(), []byte(strings.Join(lines, "\n")+"\n"), 0o600)
	if r, _ := VerifyAudit(); r.OK || !strings.Contains(r.Problem, "entry 2 was changed") {
		t.Fatalf("an edited entry must fail verification: %+v", r)
	}
	_ = os.WriteFile(auditFile(), []byte(lines[0]+"\n"+lines[2]+"\n"), 0o600)
	if r, _ := VerifyAudit(); r.OK || !strings.Contains(r.Problem, "missing") {
		t.Fatalf("a deleted entry must fail verification: %+v", r)
	}
}
