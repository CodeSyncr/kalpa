package code

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/CodeSyncr/nimbus"
)

func TestCode(t *testing.T) {
	dir := t.TempDir()
	app := nimbus.New()
	if err := (&Provider{Dir: dir}).Boot(app); err != nil {
		t.Fatal(err)
	}
	get := func(p string) *httptest.ResponseRecorder {
		w := httptest.NewRecorder()
		app.Router.ServeHTTP(w, httptest.NewRequest(http.MethodGet, p, nil))
		return w
	}
	write := func(p, s string) {
		p = filepath.Join(dir, p)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(s), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	has := func(p string, status int, words ...string) {
		t.Helper()
		w := get(p)
		if w.Code != status {
			t.Errorf("%s: %d", p, w.Code)
		}
		for _, x := range words {
			if !strings.Contains(w.Body.String(), x) {
				t.Errorf("%s doesn't say %q", p, x)
			}
		}
	}

	// Before anything is published.
	has("/code", 200, "There is no download yet", "None are published yet")
	has("/v2/code", 200, "There is no download yet", "None are published yet")
	has("/code/v1/library.json", 404)

	sum := strings.Repeat("ab", 32)
	write("library.json", `{"format":1,"extensions":[
		{"id":"kalpa.dart","name":"Dart","about":"For <b>Dart</b>","version":"1.0.0","file":"a.zip","sha256":"`+sum+`","size":2000,"readme":"## Run\n\n<script>x</script> [bad](javascript:x) `+"`f`"+`"},
		{"id":"kalpa.flutter","name":"Flutter","about":"Runs apps","version":"1.0.0","file":"b.zip","sha256":"`+sum+`","size":1,"depends":["kalpa.dart"],"readme":"Hi"}],
		"tested":[{"id":"a.b.c","name":"Other","about":"Does it"}]}`)
	write("library.json.sig", "sig")
	write("files/"+sum+"/a.zip", "PK")
	has("/code", 200, "For &lt;b&gt;Dart", `href="/code/extensions/kalpa.flutter"`, "https://open-vsx.org/extension/a/b.c", "There is no download yet")
	write("app.json", `{"version":"0.2.0","date":"2027-01-01","notes":["One <i>"],"disk":{"file":"K.dmg","sha256":"`+sum+`","size":1048577},"disk_for":"arm64","others":[{"os":"windows","kind":"exe","arch":"x86_64","file":"K.exe","sha256":"`+sum+`","size":5}]}`)
	has("/code", 200, "Version 0.2.0, 2 MB", "Apple silicon", "One &lt;i&gt;", "1 January 2027", "/code/v1/files/"+sum+"/K.dmg", "/K.exe", "64-bit Windows")
	has("/v2/code", 200, "Version 0.2.0, 2 MB", "One &lt;i&gt;", "/K.exe", "For &lt;b&gt;Dart", "https://open-vsx.org/extension/a/b.c", `src="/site/v2.js"`)
	if get("/v2/code").Header().Get("X-Robots-Tag") != "noindex" {
		t.Error("search engines may list the second design")
	}
	has("/code/extensions/kalpa.dart", 200, "<h2>Run</h2>", `href="kalpacode://extension/kalpa.dart"`, "a.zip")
	if b := get("/code/extensions/kalpa.dart").Body.String(); strings.Contains(b, "<script") || strings.Contains(b, "javascript:") {
		t.Error("a readme's own HTML got through")
	}
	has("/code/extensions/kalpa.flutter", 200, `<a href="/code/extensions/kalpa.dart">Dart</a>`)
	has("/code/extensions/kalpa.nope", 404, "Not here")
	has("/code/code.css", 200, "Rozha")
	has("/code/code.js", 200, "Ketu")
	if w := get("/code/window-1296.webp"); w.Code != 200 || w.Header().Get("Content-Type") != "image/webp" {
		t.Error("no picture")
	}
	if w := get("/code"); !strings.Contains(w.Header().Get("Content-Security-Policy"), "default-src 'none'") {
		t.Error("no policy")
	}

	has("/code/v1/library.json", 200, `"format":1`)
	has("/code/v1/library.json.sig", 200, "sig")
	has("/code/v1/files/"+sum+"/a.zip", 200, "PK")
	write("secret", "x")
	write("files/"+sum+"/.hidden", "x")
	for _, p := range []string{"/code/v1/secret", "/code/v1/files/" + sum + "/", "/code/v1/files/" + sum + "/.hidden", "/code/v1/files/", "/code/v1/files/..%2f..%2fsecret", "/code/v1/"} {
		if w := get(p); w.Code == 200 {
			t.Errorf("%s was served", p)
		}
	}
	// A change shows without a restart.
	write("library.json", `{"format":1,"extensions":[]}`)
	if err := os.Chtimes(filepath.Join(dir, "library.json"), time.Now(), time.Now().Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	has("/code", 200, "None are published yet")
}
