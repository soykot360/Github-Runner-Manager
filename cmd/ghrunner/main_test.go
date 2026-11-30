package main

import (
	"bytes"
	"strings"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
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

func TestApplicationVersion(t *testing.T) {
	original := buildinfo.Version
	t.Cleanup(func() { buildinfo.Version = original })
	buildinfo.Version = "0.1.0-dev.99"

	var output bytes.Buffer
	app := command()
	app.SetOut(&output)
	app.SetArgs([]string{"version"})
	if err := app.Execute(); err != nil {
		t.Fatal(err)
	}
	if output.String() != "0.1.0-dev.99\n" {
		t.Fatalf("reported version %q", output.String())
	}
}
