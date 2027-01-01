// Package site is the page people see at the server's address. Devices use /v1.
package site

import (
	"bytes"
	"compress/gzip"
	"crypto/sha256"
	"embed"
	"encoding/hex"
	"encoding/json"
	"html/template"
	"io/fs"
	"mime"
	"net/http"
	"path"
	"strings"

	"github.com/CodeSyncr/nimbus"
	nhttp "github.com/CodeSyncr/nimbus/http"
	"github.com/CodeSyncr/nimbus/router"
)

//go:generate go run gen.go

//go:embed static
var static embed.FS

// Everything Kalpa is made of, from the recipes.
//
//go:embed parts.json
var parts []byte

// The page uses nothing from other servers, so the browser may refuse it.
const policy = "default-src 'none'; img-src 'self'; style-src 'self'; font-src 'self'; script-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"

var types = map[string]string{
	".html":  "text/html; charset=utf-8",
	".css":   "text/css; charset=utf-8",
	".js":    "text/javascript; charset=utf-8",
	".txt":   "text/plain; charset=utf-8",
	".svg":   "image/svg+xml",
	".png":   "image/png",
	".webp":  "image/webp",
	".woff2": "font/woff2",
}

// The second design is at /v2 until it takes the first one's place.
var pages = map[string]string{"index.html": "/", "v2.html": "/v2"}

// Provider mounts the page at / and its files at /site/.
type Provider struct{}

func (p *Provider) Register(app *nimbus.App) error { return nil }

func (p *Provider) Boot(app *nimbus.App) error {
	files, err := fs.ReadDir(static, "static")
	if err != nil {
		return err
	}
	for _, f := range files {
		b, err := static.ReadFile("static/" + f.Name())
		if err != nil {
			return err
		}
		at := "/site/" + f.Name()
		if to := pages[f.Name()]; to != "" {
			at = to
			if b, err = page(b); err != nil {
				return err
			}
		}
		app.Router.Route(at, []string{http.MethodGet, http.MethodHead}, serve(f.Name(), b))
	}
	return nil
}

// page fills the list of parts into a page.
func page(b []byte) ([]byte, error) {
	var list []struct{ Name, Version, What, License, Path string }
	if err := json.Unmarshal(parts, &list); err != nil {
		return nil, err
	}
	t, err := template.New("").Parse(string(b))
	if err != nil {
		return nil, err
	}
	var out bytes.Buffer
	err = t.Execute(&out, list)
	return out.Bytes(), err
}

func serve(name string, b []byte) router.HandlerFunc {
	ct := types[path.Ext(name)]
	if ct == "" {
		ct = mime.TypeByExtension(path.Ext(name))
	}
	sum := sha256.Sum256(b)
	etag := `"` + hex.EncodeToString(sum[:8]) + `"`
	var small []byte
	if strings.HasPrefix(ct, "text/") || ct == "image/svg+xml" {
		var z bytes.Buffer
		w, _ := gzip.NewWriterLevel(&z, gzip.BestCompression)
		w.Write(b)
		w.Close()
		small = z.Bytes()
	}
	return func(c *nhttp.Context) error {
		h := c.Response.Header()
		h.Set("Content-Security-Policy", policy)
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("Referrer-Policy", "strict-origin-when-cross-origin")
		h.Set("ETag", etag)
		h.Set("Cache-Control", "public, max-age=300")
		h.Set("Vary", "Accept-Encoding")
		if name == "v2.html" {
			h.Set("X-Robots-Tag", "noindex")
		}
		if c.Request.Header.Get("If-None-Match") == etag {
			c.Response.WriteHeader(http.StatusNotModified)
			return nil
		}
		if small != nil && strings.Contains(c.Request.Header.Get("Accept-Encoding"), "gzip") {
			h.Set("Content-Encoding", "gzip")
			c.Data(http.StatusOK, ct, small)
			return nil
		}
		c.Data(http.StatusOK, ct, b)
		return nil
	}
}
