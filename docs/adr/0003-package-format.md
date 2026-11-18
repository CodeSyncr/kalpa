# ADR-0003: Package format and reproducibility

- Status: Accepted
- Date: 2026-11-18

## Context

Phase 0 needs signed internal packages and a reproducibility check: building the same recipe twice must
give identical package hashes. Packages are internal: users never install them; `kalpa compose` turns them
into images.

## Decision

### `.kpk` layout

A `.kpk` is an **uncompressed tar** with exactly three members, in this order:

| Member | Contents |
|---|---|
| `meta.json` | name, version, release, arch, license, description, depends, recipe, `recipe_sha256` (recipe.toml + patches + script), `source_sha256`, `source_date_epoch`, `payload_sha256`, `payload_size`, `installed_size`, `files` |
| `meta.json.sig` | `{"key_id", "sig"}`: Ed25519 signature over the exact bytes of `meta.json` |
| `payload.tar.zst` | the installed files, a zstd-compressed tar rooted at `/` |

The signature covers `meta.json`, and `meta.json` pins the payload by sha256, so one signature protects
everything. Readers check structure, then the payload hash, then the signature. A repository directory
also gets `index.json` + `index.json.sig`.

File name: `<name>-<version>-<release>.<arch>.kpk`. Versions can't contain `-`, so the name parses.

### Splits

A file goes to the first split (in name order) whose pattern matches it or one of its parent folders.
Everything else, including empty folders, stays in the main package. A split that matches nothing fails
the build. The main package depends on the recipe's runtime deps and its splits; each split depends on
the runtime deps.

### Reproducibility rules

- `SOURCE_DATE_EPOCH` = `$SOURCE_DATE_EPOCH` if set, else the time of the last git commit touching the recipe
  folder, else 315532800 (1980-01-01). It is passed to the build and used for every timestamp in the package.
- Payload tar: entries sorted by path; uid/gid 0 with no user or group names; mtime = epoch; no atime/ctime;
  only directories, regular files and symlinks (anything else fails the build).
- zstd: fixed level, one thread (multi-threaded output can differ), pinned library version in `go.mod`.
- Ed25519 signatures are deterministic, so with the same key the whole `.kpk` is identical, not just the payload.
- Build environment: cleared, then `TZ=UTC`, `LC_ALL=C.UTF-8`, fixed paths inside the sandbox
  (`/build/src`, `/build/obj`, `/out`), `-ffile-prefix-map`/`--remap-path-prefix`, `-trimpath` for Go.

The Gate 0 check compares both the `.kpk` sha256 and `payload_sha256` across two clean builds.

### Signing keys

`kalpa keygen` writes `keys/<name>.key` (mode 0600, git-ignored) and `keys/<name>.pub`. Phase 0 uses one
development key. Release keys, rotation and the trust chain for images are decided in Phase 2.

## Consequences

- A build tool that leaks host paths, timestamps or file order into its output shows up in the reproducibility
  check and needs a recipe fix (flags or a patch), not an exception.
- Hard links in an install root are stored as separate files. Fine for now; revisit if image size suffers.
