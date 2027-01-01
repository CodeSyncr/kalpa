// Package code serves Kalpa Code's extension library and updates (ADR-0048),
// and the pages about them. `kalpa publish-code` writes the store:
//
//	GET /code/v1/library.json(.sig)          the extensions, signed
//	GET /code/v1/app.json(.sig)              the newest version of the app, signed
//	GET /code/v1/files/<sha256>/<name>       what those two name
//	GET /code                                the page for people
//	GET /code/extensions/<id>                one extension's page
//
// As with the system's updates, the app trusts the signature and not this server.
package code

import (
	"bytes"
	"embed"
	"encoding/json"
	"errors"
	"fmt"
	"html/template"
	"io/fs"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/CodeSyncr/nimbus"
	nhttp "github.com/CodeSyncr/nimbus/http"
	"github.com/yuin/goldmark"
)

//go:embed static
var static embed.FS

// Nothing from other servers.
const policy = "default-src 'none'; img-src 'self'; style-src 'self'; font-src 'self'; script-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"

// Provider mounts the library at /code. Dir may be empty or missing: the pages then say so.
type Provider struct {
	Dir string

	mu    sync.Mutex
	stamp [2]time.Time
	now   *store
}

type file struct {
	File   string `json:"file"`
	SHA256 string `json:"sha256"`
	Size   int64  `json:"size"`
}

type extension struct {
	ID         string   `json:"id"`
	Name       string   `json:"name"`
	About      string   `json:"about"`
	Version    string   `json:"version"`
	License    string   `json:"license"`
	Categories []string `json:"categories"`
	Depends    []string `json:"depends"`
	Needs      []string `json:"needs"`
	Fetches    []string `json:"fetches"`
	Readme     string   `json:"readme"`
	file
	HTML template.HTML `json:"-"`
	Also []*extension  `json:"-"`
}

type app struct {
	Version string   `json:"version"`
	Date    string   `json:"date"`
	Notes   []string `json:"notes"`
	Disk    file     `json:"disk"`
	DiskFor string   `json:"disk_for"`
	Others  []other  `json:"others"`
}

// other is an installer for Windows or Linux.
type other struct {
	OS   string `json:"os"`   // windows or linux
	Kind string `json:"kind"` // exe, deb or tar.gz
	Arch string `json:"arch"`
	file
}

// Download is one line of the list, as people read it.
type Download struct {
	OS, Name, Label, Say, Need, Path string
}

func (a *app) Downloads() []Download {
	line := func(os, name, label, need string, f file) Download {
		size := mb(f.Size)
		return Download{os, name, label, fmt.Sprintf("Version %s, %s. %s", a.Version, size, need), need, "/code/v1/files/" + f.SHA256 + "/" + f.File}
	}
	v := []Download{line("mac", "Mac", "Disk image", "For Macs with "+chip(a.DiskFor)+" and macOS 13 or later.", a.Disk)}
	for _, o := range a.Others {
		switch o.Kind {
		case "exe":
			v = append(v, line(o.OS, "Windows", "Installer", "For 64-bit Windows 10 or 11.", o.file))
		case "deb":
			v = append(v, line(o.OS, "Linux", "Package for Debian and Ubuntu", "For 64-bit Intel and AMD computers. Tried on Ubuntu 24.04 and Debian 13.", o.file))
		case "tar.gz":
			v = append(v, line(o.OS, "Linux", "Archive with an install script", "For other Linux systems with glibc 2.35 or later, on the same computers.", o.file))
		}
	}
	return v
}

// Has says whether there is a download for a system.
func (a *app) Has(os string) bool {
	return slices.ContainsFunc(a.Others, func(o other) bool { return o.OS == os })
}

func mb(n int64) string { return fmt.Sprintf("%d MB", (n+(1<<20)-1)>>20) }

func chip(arch string) string {
	if arch == "arm64" {
		return "Apple silicon"
	}
	return "Intel"
}

type store struct {
	Extensions []*extension `json:"extensions"`
	Tested     []struct{ ID, Name, About string }
	App        *app `json:"-"`
}

func (p *Provider) Register(*nimbus.App) error { return nil }

func (p *Provider) Boot(a *nimbus.App) error {
	t, err := template.New("").Funcs(template.FuncMap{
		"kb": func(n int64) string { return fmt.Sprintf("%d KB", (n+1023)>>10) },
		"day": func(d string) string {
			t, err := time.Parse(time.DateOnly, d)
			if err != nil {
				return d
			}
			return t.Format("2 January 2006")
		},
		"link": func(id string) template.URL { return template.URL("kalpacode://extension/" + id) },
		"vsx":  func(id string) string { return "https://open-vsx.org/extension/" + strings.Replace(id, ".", "/", 1) },
	}).ParseFS(static, "static/*.html")
	if err != nil {
		return err
	}
	get := []string{http.MethodGet, http.MethodHead}
	for name, kind := range map[string]string{"*.css": "text/css; charset=utf-8", "*.js": "text/javascript; charset=utf-8", "*.webp": "image/webp"} {
		found, err := fs.Glob(static, "static/"+name)
		if err != nil {
			return err
		}
		for _, f := range found {
			b, err := static.ReadFile(f)
			if err != nil {
				return err
			}
			a.Router.Route("/code/"+path.Base(f), get, func(c *nhttp.Context) error {
				head(c, "public, max-age=300")
				c.Data(http.StatusOK, kind, b)
				return nil
			})
		}
	}
	page := func(c *nhttp.Context, status int, name string, data any) error {
		var b bytes.Buffer
		if err := t.ExecuteTemplate(&b, name, data); err != nil {
			return err
		}
		head(c, "public, max-age=60")
		c.Data(status, "text/html; charset=utf-8", b.Bytes())
		return nil
	}
	a.Router.Route("/code", get, func(c *nhttp.Context) error { return page(c, http.StatusOK, "code.html", p.load()) })
	// The second design, until it takes the first one's place. Its style and script are the site's.
	a.Router.Route("/v2/code", get, func(c *nhttp.Context) error {
		c.Response.Header().Set("X-Robots-Tag", "noindex")
		return page(c, http.StatusOK, "v2.html", p.load())
	})
	a.Router.Route("/code/extensions", get, func(c *nhttp.Context) error {
		http.Redirect(c.Response, c.Request, "/code#extensions", http.StatusFound)
		return nil
	})
	a.Router.Route("/code/extensions/:id", get, func(c *nhttp.Context) error {
		for _, e := range p.load().Extensions {
			if e.ID == path.Base(c.Request.URL.Path) {
				return page(c, http.StatusOK, "extension.html", e)
			}
		}
		return page(c, http.StatusNotFound, "missing.html", nil)
	})
	a.Router.Mount("/code/v1/", http.StripPrefix("/code/v1", http.HandlerFunc(p.serve)))
	return nil
}

func head(c *nhttp.Context, cache string) {
	h := c.Response.Header()
	h.Set("Content-Security-Policy", policy)
	h.Set("X-Content-Type-Options", "nosniff")
	h.Set("Referrer-Policy", "strict-origin-when-cross-origin")
	h.Set("Cache-Control", cache)
}

// load reads the store, and again only after it changed. What can't be read is
// left out: the pages say what isn't there.
func (p *Provider) load() *store {
	p.mu.Lock()
	defer p.mu.Unlock()
	var stamp [2]time.Time
	for i, n := range []string{"library.json", "app.json"} {
		if fi, err := os.Stat(filepath.Join(p.Dir, n)); err == nil {
			stamp[i] = fi.ModTime()
		}
	}
	if p.now != nil && p.stamp == stamp {
		return p.now
	}
	s := &store{}
	read := func(name string, v any) bool {
		b, err := os.ReadFile(filepath.Join(p.Dir, name))
		if err == nil {
			err = json.Unmarshal(b, v)
		}
		if err != nil && !errors.Is(err, fs.ErrNotExist) {
			fmt.Fprintf(os.Stderr, "code: %s: %v\n", name, err)
		}
		return err == nil
	}
	if !read("library.json", s) {
		s = &store{}
	}
	if a := (&app{}); read("app.json", a) {
		s.App = a
	}
	by := map[string]*extension{}
	for _, e := range s.Extensions {
		by[e.ID] = e
	}
	for _, e := range s.Extensions {
		for _, d := range e.Depends {
			if x := by[d]; x != nil {
				e.Also = append(e.Also, x)
			}
		}
		// Goldmark leaves out HTML and links that aren't plain ones by itself.
		var b bytes.Buffer
		if goldmark.Convert([]byte(e.Readme), &b) == nil {
			e.HTML = template.HTML(b.String())
		}
	}
	p.now, p.stamp = s, stamp
	return s
}

var (
	lists = regexp.MustCompile(`^/(library|app)\.json(\.sig)?$`)
	files = regexp.MustCompile(`^/files/[0-9a-f]{64}/[A-Za-z0-9_-][A-Za-z0-9._-]{0,120}$`)
)

func (p *Provider) serve(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
		return
	}
	n := r.URL.Path
	list := lists.MatchString(n)
	f := filepath.Join(p.Dir, filepath.FromSlash(n))
	if fi, err := os.Stat(f); p.Dir == "" || !list && !files.MatchString(n) || err != nil || !fi.Mode().IsRegular() {
		http.NotFound(w, r)
		return
	}
	w.Header().Set("X-Content-Type-Options", "nosniff")
	switch {
	case list:
		w.Header().Set("Cache-Control", "no-cache")
		w.Header().Set("Content-Type", "application/json")
	default:
		w.Header().Set("Cache-Control", "public, max-age=31536000, immutable")
		w.Header().Set("Content-Disposition", "attachment")
		if strings.HasSuffix(n, ".dmg") {
			w.Header().Set("Content-Type", "application/x-apple-diskimage")
		}
	}
	http.ServeFile(w, r, f)
}
