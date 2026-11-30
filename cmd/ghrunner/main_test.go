package main

import (
	"strings"
	"testing"
)

func TestTokenInput(t *testing.T) {
	for _, tc := range []struct {
		name, input, want string
	}{
		{"single line", "ghp_example\r\n", "ghp_example"},
		{"no trailing newline", "ghp_example", "ghp_example"},
		{"empty", "\n", ""},
		{"additional input", "ghp_example\nmore", ""},
		{"spaces", "ghp_example secret", ""},
		{"too long", strings.Repeat("a", 2561), ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got, err := readToken(strings.NewReader(tc.input))
			if got != tc.want || (err == nil) != (tc.want != "") {
				t.Fatalf("unexpected token parsing result: %v", err)
			}
		})
	}
}
