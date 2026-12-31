// Package updates serves Kalpa's update store (docs/adr/0010-update-format.md)
// as a Nimbus provider. The store is plain files written by `kalpa publish`:
//
//	GET /v1/<channel>/<image>/<arch>/manifest.json   latest release, signed
//	GET /v1/<channel>/<image>/<arch>/manifest.json.sig
//	GET /v1/releases/<image>/<arch>/<version>/manifest.json(.sig)
//	GET /v1/chunks/<aa>/<sha256>.zst
//	GET /v1/channels                                   channels with releases
//
// Integrity never depends on this server: kalpad checks the manifest
// signature and every chunk's hash.
package updates

import (
	"net/http"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"sort"
	"strings"

	"github.com/CodeSyncr/nimbus"
	nhttp "github.com/CodeSyncr/nimbus/http"
)

// Provider mounts the update store at /v1.
type Provider struct {
	Dir string // the store folder
}

func (p *Provider) Register(app *nimbus.App) error { return nil }

func (p *Provider) Boot(app *nimbus.App) error {
	app.Router.Get("/v1/channels", p.channels)
	app.Router.Mount("/v1/", http.StripPrefix("/v1", Handler(p.Dir)))
	return nil
}

func (p *Provider) channels(c *nhttp.Context) error {
	ents, _ := os.ReadDir(p.Dir)
	out := []string{}
	for _, e := range ents {
		if e.IsDir() && e.Name() != "chunks" && e.Name() != "releases" && e.Name() != "code" && nameRe.MatchString(e.Name()) {
			out = append(out, e.Name())
		}
	}
	sort.Strings(out)
	return c.JSON(http.StatusOK, map[string]any{"channels": out})
}

var (
	nameRe  = regexp.MustCompile(`^[a-z0-9][a-z0-9._-]{0,63}$`)
	chunkRe = regexp.MustCompile(`^/chunks/[0-9a-f]{2}/[0-9a-f]{64}\.zst$`)
)

// allowed reports whether a request path names a file the store serves.
func allowed(p string) bool {
	if chunkRe.MatchString(p) {
		return p[8:10] == p[11:13]
	}
	parts := strings.Split(strings.TrimPrefix(p, "/"), "/")
	last := parts[len(parts)-1]
	if last != "manifest.json" && last != "manifest.json.sig" {
		return false
	}
	dirs := parts[:len(parts)-1]
	switch {
	case len(dirs) == 3 && dirs[0] != "code" && dirs[0] != "releases" && dirs[0] != "chunks":
	case len(dirs) == 4 && dirs[0] == "releases":
	default:
		return false
	}
	for _, d := range dirs {
		if !nameRe.MatchString(d) {
			return false
		}
	}
	return true
}

// Handler serves the store's files read-only; anything else is 404.
func Handler(dir string) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet && r.Method != http.MethodHead {
			http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
			return
		}
		p := path.Clean(r.URL.Path)
		if p != r.URL.Path || !allowed(p) {
			http.NotFound(w, r)
			return
		}
		f := filepath.Join(dir, filepath.FromSlash(p))
		if fi, err := os.Stat(f); err != nil || !fi.Mode().IsRegular() {
			http.NotFound(w, r)
			return
		}
		if strings.HasPrefix(p, "/chunks/") || strings.HasPrefix(p, "/releases/") {
			w.Header().Set("Cache-Control", "public, max-age=31536000, immutable") // content-addressed
		} else {
			w.Header().Set("Cache-Control", "no-cache") // a channel's latest changes
		}
		http.ServeFile(w, r, f)
	})
}
