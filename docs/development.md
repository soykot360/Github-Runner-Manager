# Development guide

Follow the platform dependencies in the [README](../README.md). Run commands
from the repository root.

```sh
go mod verify
go vet ./...
go test -race ./...
npm --prefix desktop/ui ci --ignore-scripts
npm --prefix desktop/ui run typecheck
npm --prefix desktop/ui run build
go build -tags desktop,production ./desktop
actionlint
```

The desktop build embeds the frontend bundle. The CLI can be built separately
with `go build ./cmd/ghrunner`. The CI matrix checks native vault integration,
SQLCipher, desktop startup, and the staged upstream runner executable.

Schema migrations are applied in a transaction during SQLCipher initialization.
Preserve old rows, increment the schema version for schema changes, and test
opening the previous format. The [architecture](architecture.md) describes
module boundaries. The [release policy](release-policy.md) describes promotion.
