package accounts

import (
	"testing"
)

func TestValidCLISelection(t *testing.T) {
	for _, tc := range []struct {
		host, login string
		valid       bool
	}{
		{"github.com", "example-user", true},
		{"git.enterprise.example", "someone_example", true},
		{"https://github.com", "example", false},
		{"github.com:443", "example", false},
		{"github.com", "--hostname", false},
		{"github.com", "another user", false},
	} {
		if valid := validCLISelection(tc.host, tc.login); valid != tc.valid {
			t.Errorf("validCLISelection(%q, %q) = %t, want %t", tc.host, tc.login, valid, tc.valid)
		}
	}
}
