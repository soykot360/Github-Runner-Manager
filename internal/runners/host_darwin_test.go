package runners

import (
	"slices"
	"testing"
)

func TestGroupMembers(t *testing.T) {
	for out, want := range map[string][]string{
		"No such key: GroupMembership\n":                    nil, // a group created a moment ago
		"GroupMembership: ghr-a ghr-b\n":                    {"ghr-a", "ghr-b"},
		"GroupMembership:\n ghr-a\n":                        {"ghr-a"},
		"<dscl_cmd> DS Error: -14136 (eDSRecordNotFound)\n": nil,
	} {
		if got := groupMembers(out); !slices.Equal(got, want) {
			t.Errorf("groupMembers(%q) = %q, want %q", out, got, want)
		}
	}
}
