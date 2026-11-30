package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"runtime"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

var version = "development"

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func run(args []string) error {
	if len(args) == 0 || args[0] == "help" || args[0] == "--help" {
		fmt.Println("ghrunner — development preview")
		fmt.Println("Commands: version, doctor, account verify, repos, orgs, runners repo OWNER/REPO, runners org ORG")
		fmt.Println("GitHub commands use GHRUNNER_TOKEN from the environment; never pass tokens as command arguments.")
		return nil
	}
	switch args[0] {
	case "version":
		fmt.Println(version)
		return nil
	case "doctor":
		report := map[string]any{"os": runtime.GOOS, "arch": runtime.GOARCH}
		for _, name := range []string{"git", "docker", "systemctl", "launchctl", "sc.exe"} {
			_, err := exec.LookPath(name)
			report[name] = err == nil
		}
		return output(report)
	}
	var endpoint string
	switch args[0] {
	case "account":
		if len(args) != 2 || args[1] != "verify" {
			return fmt.Errorf("usage: ghrunner account verify")
		}
		endpoint = "/user"
	case "repos":
		endpoint = "/user/repos"
	case "orgs":
		endpoint = "/user/orgs"
	case "runners":
		if len(args) != 3 {
			return fmt.Errorf("usage: ghrunner runners repo OWNER/REPO | org ORG")
		}
		var err error
		endpoint, err = githubapi.RunnerEndpoint(args[1], args[2])
		if err != nil {
			return err
		}
	default:
		return fmt.Errorf("unknown command; use ghrunner --help")
	}
	client, err := githubapi.New(os.Getenv("GHRUNNER_TOKEN"))
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	if args[0] == "account" {
		var user githubapi.User
		if err := client.Get(ctx, endpoint, &user); err != nil {
			return err
		}
		return output(user)
	}
	items, err := client.List(ctx, endpoint, args[0] == "runners")
	if err != nil {
		return err
	}
	return output(items)
}

func output(v any) error {
	enc := json.NewEncoder(os.Stdout)
	enc.SetIndent("", "  ")
	return enc.Encode(v)
}
