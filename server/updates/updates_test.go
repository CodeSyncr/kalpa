package updates

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
)

func TestHandler(t *testing.T) {
	dir := t.TempDir()
	sha := "ab"
	for len(sha) < 64 {
		sha += "c"
	}
	files := map[string]string{
		"dev/kalpa-pc/x86_64/manifest.json":                 "{}",
		"releases/kalpa-pc/x86_64/20261121.1/manifest.json": "{}",
		"chunks/ab/" + sha + ".zst":                         "z",
		"secret.txt":                                        "no",
	}
	for p, b := range files {
		os.MkdirAll(filepath.Dir(filepath.Join(dir, p)), 0o755)
		os.WriteFile(filepath.Join(dir, p), []byte(b), 0o644)
	}
	h := Handler(dir)
	for p, want := range map[string]int{
		"/dev/kalpa-pc/x86_64/manifest.json":                 200,
		"/releases/kalpa-pc/x86_64/20261121.1/manifest.json": 200,
		"/chunks/ab/" + sha + ".zst":                         200,
		"/chunks/cd/" + sha + ".zst":                         404, // prefix must match the hash
		"/secret.txt":                                        404,
		"/dev/kalpa-pc/x86_64/../../../secret.txt":           404,
		"/dev/kalpa-pc/x86_64/manifest.json/":                404,
		"/dev/kalpa-pc/manifest.json":                        404,
	} {
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, p, nil))
		if rec.Code != want {
			t.Errorf("%s: %d, want %d", p, rec.Code, want)
		}
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodPost, "/dev/kalpa-pc/x86_64/manifest.json", nil))
	if rec.Code != 405 {
		t.Errorf("POST: %d", rec.Code)
	}
}
