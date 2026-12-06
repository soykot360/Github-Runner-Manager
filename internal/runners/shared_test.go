//go:build linux || darwin

package runners

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// Two runners share a user and a folder grant. When the peer's journal cannot
// be read, removing the other runner must change nothing shared: the user, the
// grant, its saved permissions and the peer's service all survive.
func TestDamagedPeerJournalFailsClosed(t *testing.T) {
	for name, damage := range map[string]func(path string) error{
		"corrupt":    func(p string) error { return os.WriteFile(p, []byte(`{"request": {"name": "build-02"`), 0o644) },
		"unreadable": func(p string) error { return errors.Join(os.Remove(p), os.Mkdir(p, 0o700)) }, // read fails even as root
	} {
		t.Run(name, func(t *testing.T) {
			first := setupBase(t)
			shared := rootFolder(t)
			first.Folders = []FolderGrant{{Path: shared, Access: ReadWrite}}
			h := newFake()
			if _, err := Install(context.Background(), h, first, token, 0, nil); err != nil {
				t.Fatal(err)
			}
			second := first
			second.Name, second.CreateUser = "build-02", false
			if _, err := Install(context.Background(), h, second, token, 0, nil); err != nil {
				t.Fatal(err)
			}
			peer := filepath.Join(journalDir(), second.Name+".json")
			good, err := os.ReadFile(peer)
			if err != nil {
				t.Fatal(err)
			}
			if err := damage(peer); err != nil {
				t.Fatal(err)
			}
			before, _ := os.ReadFile(filepath.Join(journalDir(), first.Name+".json"))

			if _, err := PlanRemoval(first.Name, RemoveOptions{DeleteUser: true}); !errors.Is(err, ErrDependenciesUnknown) {
				t.Fatalf("removal plan with an unreadable peer journal: %v", err)
			}
			_, err = Remove(context.Background(), h, first.Name, RemoveOptions{DeleteUser: true, DeleteWorkspace: true}, 0, nil)
			if !errors.Is(err, ErrDependenciesUnknown) || !strings.Contains(err.Error(), second.Name) || !strings.Contains(err.Error(), "restore-runners") {
				t.Fatalf("removal must refuse and name the damaged journal and a recovery: %v", err)
			}
			if _, ok := h.users[first.User]; !ok || h.grants[shared] != ReadWrite || !h.rootless[first.User] || !h.service.Installed {
				t.Fatalf("shared state changed: users=%v grants=%v rootless=%v service=%+v", h.users, h.grants, h.rootless, h.service)
			}
			if priors, err := loadPriors(first.User); err != nil || len(priors) == 0 {
				t.Fatalf("saved permissions lost: %v %v", priors, err)
			}
			if after, _ := os.ReadFile(filepath.Join(journalDir(), first.Name+".json")); string(after) != string(before) {
				t.Fatal("the refused removal changed the runner's journal")
			}
			if _, err := Repair(context.Background(), h, first.Name, 0, true, nil); !errors.Is(err, ErrDependenciesUnknown) {
				t.Fatalf("repair would recompute shared policies without the peer: %v", err)
			}
			third := second
			third.Name = "build-03"
			if _, err := Install(context.Background(), h, third, token, 0, nil); !errors.Is(err, ErrDependenciesUnknown) {
				t.Fatalf("setup on a user with an unknown peer: %v", err)
			}
			if _, damaged, _ := listAll(); len(damaged) != 1 || damaged[0].Name != second.Name {
				t.Fatalf("damaged journal not reported: %+v", damaged)
			}
			if recs, err := List(); err != nil || len(recs) != 1 {
				t.Fatalf("display list: %v %v", recs, err)
			}

			// Once the journal is back, the usual cleanup proceeds.
			_ = os.RemoveAll(peer)
			if err := os.WriteFile(peer, good, 0o644); err != nil {
				t.Fatal(err)
			}
			for _, n := range []string{first.Name, second.Name} {
				if _, err := Remove(context.Background(), h, n, RemoveOptions{DeleteUser: true, DeleteWorkspace: true}, 0, nil); err != nil {
					t.Fatalf("remove %s: %v", n, err)
				}
			}
			if _, ok := h.users[first.User]; ok || len(h.grants) != 0 || h.rootless[first.User] {
				t.Fatalf("last-runner cleanup left: users=%v grants=%v rootless=%v", h.users, h.grants, h.rootless)
			}
		})
	}
}

// OS rights the manager added (Windows: service sign-in) are taken back only
// when the last runner of a kept user goes; a deleted user's record goes too.
func TestRightsReleasedByLastRunner(t *testing.T) {
	first := setupBase(t)
	h := newFake()
	if _, err := Install(context.Background(), h, first, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	second := first
	second.Name, second.CreateUser = "build-02", false
	if _, err := Install(context.Background(), h, second, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	if err := noteAddedRight(first.User, "SeServiceLogonRight"); err != nil {
		t.Fatal(err)
	}
	if _, err := Remove(context.Background(), h, first.Name, RemoveOptions{}, 0, nil); err != nil || len(h.released) != 0 {
		t.Fatalf("rights released while build-02 still runs as the user: %v %v", h.released, err)
	}
	// build-01's journal stays for its kept workspace; it is no longer a peer.
	if _, err := LoadRecord(first.Name); err != nil {
		t.Fatalf("journal of a kept workspace: %v", err)
	}
	if _, err := Remove(context.Background(), h, second.Name, RemoveOptions{}, 0, nil); err != nil || len(h.released) != 1 || h.released[0] != first.User {
		t.Fatalf("the last runner of a kept user must release its rights once: %v %v", h.released, err)
	}

	// A user the manager deletes loses every right with the account.
	third := first
	third.Name, third.User = "build-03", "ghr-build-03"
	if _, err := Install(context.Background(), h, third, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	if err := noteAddedRight(third.User, "SeServiceLogonRight"); err != nil {
		t.Fatal(err)
	}
	h.released = nil
	if _, err := Remove(context.Background(), h, third.Name, RemoveOptions{DeleteUser: true, DeleteWorkspace: true}, 0, nil); err != nil || len(h.released) != 0 {
		t.Fatalf("delete user: %v %v", h.released, err)
	}
	if rights, err := loadAddedRights(third.User); err != nil || rights != nil {
		t.Fatalf("rights record kept after the user was deleted: %v %v", rights, err)
	}
}
