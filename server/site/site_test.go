package site

import (
	"bytes"
	"compress/gzip"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	"github.com/CodeSyncr/nimbus"
)

func TestPage(t *testing.T) {
	app := nimbus.New()
	if err := (&Provider{}).Boot(app); err != nil {
		t.Fatal(err)
	}
	get := func(p string, header ...string) *httptest.ResponseRecorder {
		r := httptest.NewRequest(http.MethodGet, p, nil)
		for i := 0; i < len(header); i += 2 {
			r.Header.Set(header[i], header[i+1])
		}
		w := httptest.NewRecorder()
		app.Router.ServeHTTP(w, r)
		return w
	}
	w := get("/")
	if w.Code != 200 || !strings.HasPrefix(w.Header().Get("Content-Type"), "text/html") {
		t.Fatalf("/: %d %s", w.Code, w.Header().Get("Content-Type"))
	}
	if got := get("/", "If-None-Match", w.Header().Get("ETag")); got.Code != http.StatusNotModified || got.Body.Len() != 0 {
		t.Errorf("same page again: %d, %d bytes", got.Code, got.Body.Len())
	}
	page := w.Body.String()

	// Every file the page and its scripts ask for is there.
	files := map[string]bool{}
	for _, m := range regexp.MustCompile(`"(?:https://kalpa\.nimbusgo\.space)?(/site/[^"]+)"`).FindAllStringSubmatch(page, -1) {
		files[m[1]] = true
	}
	for name := range files {
		f := get(name)
		if f.Code != 200 || f.Body.Len() == 0 || f.Header().Get("Content-Type") == "" {
			t.Errorf("%s: %d", name, f.Code)
		}
		for _, m := range regexp.MustCompile(`from '(/site/[^']+)'|url\((/site/[^)]+)\)`).FindAllStringSubmatch(f.Body.String(), -1) {
			if g := get(m[1] + m[2]); g.Code != 200 {
				t.Errorf("%s, from %s: %d", m[1]+m[2], name, g.Code)
			}
		}
	}
	if len(files) < 10 || !files["/site/card.png"] {
		t.Errorf("the page asks for only %d files: %v", len(files), files)
	}
	for _, m := range regexp.MustCompile(`href="#([^"]+)"`).FindAllStringSubmatch(page, -1) {
		if !strings.Contains(page, `id="`+m[1]+`"`) {
			t.Errorf("#%s goes nowhere", m[1])
		}
	}
	// The browser refuses these, by our own policy.
	if m := regexp.MustCompile(`<style|<script>|\s(?:style|on[a-z]+)="`).FindString(page); m != "" {
		t.Errorf("%q does not work under the page's policy", m)
	}
	if f := get("/site/index.html"); f.Code != 404 {
		t.Errorf("/site/index.html: %d", f.Code)
	}

	z := get("/", "Accept-Encoding", "gzip, br")
	r, err := gzip.NewReader(z.Body)
	if err != nil || z.Header().Get("Content-Encoding") != "gzip" {
		t.Fatalf("asked for gzip: %v, %v", z.Header(), err)
	}
	if b, err := io.ReadAll(r); err != nil || !bytes.Equal(b, []byte(page)) {
		t.Errorf("the compressed page is another one: %d bytes, %v", len(b), err)
	}
	if f := get("/site/card.png", "Accept-Encoding", "gzip"); f.Header().Get("Content-Encoding") != "" {
		t.Error("compressed a picture")
	}
}

// The second design. Kalpa Code's pictures on it come from the code package.
func TestV2(t *testing.T) {
	app := nimbus.New()
	if err := (&Provider{}).Boot(app); err != nil {
		t.Fatal(err)
	}
	get := func(p string) *httptest.ResponseRecorder {
		w := httptest.NewRecorder()
		app.Router.ServeHTTP(w, httptest.NewRequest(http.MethodGet, p, nil))
		return w
	}
	w := get("/v2")
	page := w.Body.String()
	if w.Code != 200 || w.Header().Get("X-Robots-Tag") != "noindex" || !strings.Contains(page, "/recipe.toml") {
		t.Fatalf("/v2: %d %v", w.Code, w.Header())
	}
	if get("/").Header().Get("X-Robots-Tag") != "" {
		t.Error("the first page is hidden from search engines")
	}
	found := regexp.MustCompile(`/site/[a-z0-9.-]+`).FindAllString(page+get("/site/v2.css").Body.String(), -1)
	if len(found) < 10 {
		t.Errorf("only %d files", len(found))
	}
	for _, f := range found {
		if g := get(f); g.Code != 200 || g.Header().Get("Content-Type") == "" {
			t.Errorf("%s: %d", f, g.Code)
		}
	}
	for _, m := range regexp.MustCompile(`href="#([^"]+)"`).FindAllStringSubmatch(page, -1) {
		if !strings.Contains(page, `id="`+m[1]+`"`) {
			t.Errorf("#%s goes nowhere", m[1])
		}
	}
	if m := regexp.MustCompile(`<style|<script>|\s(?:style|on[a-z]+)="`).FindString(page); m != "" {
		t.Errorf("%q does not work under the page's policy", m)
	}
}

func TestParts(t *testing.T) {
	var list []struct{ Name, Version, What, License, Path string }
	if err := json.Unmarshal(parts, &list); err != nil || len(list) < 100 {
		t.Fatalf("%d parts, %v", len(list), err)
	}
	b, err := static.ReadFile("static/index.html")
	if err != nil {
		t.Fatal(err)
	}
	if b, err = page(b); err != nil {
		t.Fatal(err)
	}
	if n := strings.Count(string(b), "data-version="); n != len(list) || strings.Contains(string(b), "{{") {
		t.Errorf("%d of %d parts on the page", n, len(list))
	}
	recipes := "../../recipes"
	if _, err := os.Stat(recipes); err != nil {
		t.Skip("no recipes beside the server")
	}
	for _, p := range list {
		if strings.Contains(p.Path, "anuvad") {
			t.Errorf("%s: its source isn't published", p.Name)
		}
		if p.What == "" || p.License == "" {
			t.Errorf("%s: no description or licence", p.Name)
		}
		if _, err := os.Stat(filepath.Join(recipes, p.Path, "recipe.toml")); err != nil {
			t.Errorf("%s links to nothing: go generate ./site", p.Name)
		}
	}
}
