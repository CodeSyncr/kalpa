package reports

import (
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/CodeSyncr/nimbus"
)

const good = `{"format":1,"kind":"hardware","image":"kalpa-handheld","version":"20261230.1","arch":"x86_64","kernel":"7.3.5-kalpa","vendor":"Valve","product":"Jupiter","firmware":["amdgpu/a.bin"],"devices":[{"bus":"pci","id":"14c3:0616","class":"028000"}]}`

func server(t *testing.T) http.Handler {
	t.Helper()
	app := nimbus.New()
	if err := (&Provider{Store: &Store{Dir: t.TempDir()}, Token: "secret"}).Boot(app); err != nil {
		t.Fatal(err)
	}
	return app.Router
}

func do(h http.Handler, method, body, token string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, "/v1/reports", strings.NewReader(body))
	if token != "" {
		r.Header.Set("Authorization", "Bearer "+token)
	}
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func TestSendAndRead(t *testing.T) {
	h := server(t)
	for range 2 { // the second is the same report
		if w := do(h, "POST", good, ""); w.Code != http.StatusAccepted {
			t.Fatalf("send: %d %s", w.Code, w.Body)
		}
	}
	for _, token := range []string{"", "wrong"} {
		if w := do(h, "GET", "", token); w.Code != http.StatusUnauthorized || strings.Contains(w.Body.String(), "Jupiter") {
			t.Errorf("read with token %q: %d %s", token, w.Code, w.Body)
		}
	}
	w := do(h, "GET", "", "secret")
	lines := strings.Split(strings.TrimSpace(w.Body.String()), "\n")
	var s Stored
	if w.Code != 200 || len(lines) != 1 || json.Unmarshal([]byte(lines[0]), &s) != nil || s.Report.Devices[0].ID != "14c3:0616" || s.Received == 0 {
		t.Errorf("read: %d %s", w.Code, w.Body)
	}
}

func TestNoTokenSetMeansNobodyReads(t *testing.T) {
	app := nimbus.New()
	(&Provider{Store: &Store{Dir: t.TempDir()}}).Boot(app)
	r := httptest.NewRequest("GET", "/v1/reports", nil)
	r.Header.Set("Authorization", "Bearer ")
	w := httptest.NewRecorder()
	app.Router.ServeHTTP(w, r)
	if w.Code != http.StatusUnauthorized {
		t.Error(w.Code)
	}
}

func TestRefused(t *testing.T) {
	h := server(t)
	for name, body := range map[string]string{
		"not JSON":      "hello",
		"unknown field": strings.Replace(good, `"kind"`, `"email":"a@b","kind"`, 1),
		"two reports":   good + good,
		"kind":          strings.Replace(good, "hardware", "advert", 1),
		"path":          strings.Replace(good, "20261230.1", "../../etc", 1),
		"device":        strings.Replace(good, "14c3:0616", "<script>", 1),
		"terminal code": strings.Replace(good, "Jupiter", `\u001b[2J`, 1),
	} {
		if w := do(h, "POST", body, ""); w.Code != http.StatusBadRequest {
			t.Errorf("%s: %d", name, w.Code)
		}
	}
	if w := do(h, "POST", strings.Repeat("x", MaxBody+1), ""); w.Code != http.StatusRequestEntityTooLarge {
		t.Errorf("too long: %d", w.Code)
	}
}

func TestOneSenderIsLimited(t *testing.T) {
	h := server(t)
	last := 0
	for range perHour + 1 {
		last = do(h, "POST", good, "").Code
	}
	if last != http.StatusTooManyRequests {
		t.Error(last)
	}
}

func TestFull(t *testing.T) {
	s := &Store{Dir: t.TempDir(), Max: 1}
	r, err := Parse([]byte(good))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.Add(r); err != nil {
		t.Fatal(err)
	}
	r.Kernel = "other"
	if _, err := s.Add(r); !errors.Is(err, ErrFull) {
		t.Error(err)
	}
}
