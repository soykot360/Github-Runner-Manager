//go:build !linux

package appupdate

import (
	"context"
	"errors"
)

func RunSystemUpdate(_ context.Context, _, _, _, _, _, _ string) error {
	return errors.New("system package updates are only available on supported Ubuntu installations")
}
