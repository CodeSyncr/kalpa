// Package reports takes in what devices report (docs/adr/0054-reports-and-automatic-updates.md)
// as a Nimbus provider:
//
//	POST /v1/reports               a report, from any device
//	GET  /v1/reports?since=UNIX    all since then, one JSON object a line; needs the token
//
// A report is a file named after its own sha256, so one sent twice is kept once.
// The sender's address is used to limit how much it sends, and never written down.
package reports

import (
	"bytes"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/CodeSyncr/nimbus"
	nhttp "github.com/CodeSyncr/nimbus/http"
	"github.com/CodeSyncr/nimbus/middleware"
)

const (
	Format = 1
	// MaxBody is far above a real report: a crash log is about 10 KB.
	MaxBody = 128 << 10
	// MaxStored bounds the disk a flood can fill: about 2.5 GB at worst.
	MaxStored = 20000
	perHour   = 30
)

// Report is what a device sends. Everything in it is a claim by a stranger.
type Report struct {
	Format  int      `json:"format"`
	Kind    string   `json:"kind"` // crash, hardware or update
	Image   string   `json:"image"`
	Version string   `json:"version"`
	Arch    string   `json:"arch"`
	Kernel  string   `json:"kernel"`
	Vendor  string   `json:"vendor"`
	Product string   `json:"product"`
	Reason  string   `json:"reason,omitempty"`   // crash: its first line; update: the version that didn't start
	Log     string   `json:"log,omitempty"`      // crash: the end of the kernel's log
	Missing []string `json:"firmware,omitempty"` // firmware files the kernel asked for and didn't get
	Devices []Device `json:"devices,omitempty"`  // hardware no driver took
	Units   []string `json:"units,omitempty"`    // services that failed
}

type Device struct {
	Bus   string `json:"bus"`
	ID    string `json:"id"` // vendor:device
	Class string `json:"class"`
}

// Stored is a report as the token's holder reads it.
type Stored struct {
	ID       string `json:"id"`
	Received int64  `json:"received"`
	Report   Report `json:"report"`
}

var (
	nameRe = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._+-]{0,63}$`)
	busRe  = regexp.MustCompile(`^(pci|usb)$`)
	idRe   = regexp.MustCompile(`^[0-9a-f]{4}:[0-9a-f]{4}$`)
	hexRe  = regexp.MustCompile(`^[0-9a-f]{2,8}$`)
	fileRe = regexp.MustCompile(`^[0-9a-f]{64}\.json$`)
)

// text allows a line of printable text; log also allows new lines and tabs.
func text(s string, most int, log bool) bool {
	if len(s) > most {
		return false
	}
	for _, r := range s {
		if (r < ' ' && !(log && (r == '\n' || r == '\t'))) || (r >= 0x7f && r < 0xa0) || r == 0xfffd {
			return false
		}
	}
	return true
}

// Parse checks a report's shape: known fields only, all within bounds.
func Parse(body []byte) (*Report, error) {
	d := json.NewDecoder(bytes.NewReader(body))
	d.DisallowUnknownFields()
	var r Report
	if err := d.Decode(&r); err != nil {
		return nil, errors.New("not a report")
	}
	if _, err := d.Token(); err != io.EOF {
		return nil, errors.New("more than one report")
	}
	switch {
	case r.Format != Format:
		return nil, fmt.Errorf("format %d, not %d", r.Format, Format)
	case r.Kind != "crash" && r.Kind != "hardware" && r.Kind != "update":
		return nil, errors.New("unknown kind")
	case !nameRe.MatchString(r.Image), !nameRe.MatchString(r.Version), !nameRe.MatchString(r.Arch), !nameRe.MatchString(r.Kernel):
		return nil, errors.New("bad image, version, arch or kernel")
	case !text(r.Vendor, 64, false), !text(r.Product, 64, false), !text(r.Reason, 300, false), !text(r.Log, 64<<10, true):
		return nil, errors.New("bad text")
	case len(r.Missing) > 100, len(r.Devices) > 100, len(r.Units) > 100:
		return nil, errors.New("too many")
	}
	for _, s := range append(append([]string{}, r.Missing...), r.Units...) {
		if s == "" || !text(s, 200, false) {
			return nil, errors.New("bad name")
		}
	}
	for _, x := range r.Devices {
		if !busRe.MatchString(x.Bus) || !idRe.MatchString(x.ID) || !hexRe.MatchString(x.Class) {
			return nil, errors.New("bad device")
		}
	}
	return &r, nil
}

// Store keeps reports as files in Dir.
type Store struct {
	Dir string
	Max int // MaxStored when 0

	mu sync.Mutex
}

var ErrFull = errors.New("the store is full")

func (s *Store) files() ([]os.DirEntry, error) {
	all, err := os.ReadDir(s.Dir)
	if os.IsNotExist(err) {
		return nil, nil
	}
	var out []os.DirEntry
	for _, e := range all {
		if fileRe.MatchString(e.Name()) {
			out = append(out, e)
		}
	}
	return out, err
}

// Add keeps r and returns its id.
func (s *Store) Add(r *Report) (string, error) {
	b, err := json.Marshal(r)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(b)
	id := hex.EncodeToString(sum[:])
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := os.MkdirAll(s.Dir, 0o700); err != nil {
		return "", err
	}
	name := filepath.Join(s.Dir, id+".json")
	if _, err := os.Stat(name); err == nil {
		return id, nil
	}
	have, err := s.files()
	if err != nil {
		return "", err
	}
	most := s.Max
	if most == 0 {
		most = MaxStored
	}
	if len(have) >= most {
		return "", ErrFull
	}
	tmp := filepath.Join(s.Dir, ".new")
	if err := os.WriteFile(tmp, b, 0o600); err != nil {
		return "", err
	}
	return id, os.Rename(tmp, name)
}

// Since returns the reports received at or after t, oldest first.
func (s *Store) Since(t int64) ([]Stored, error) {
	files, err := s.files()
	if err != nil {
		return nil, err
	}
	var out []Stored
	for _, e := range files {
		fi, err := e.Info()
		if err != nil || fi.ModTime().Unix() < t {
			continue
		}
		b, err := os.ReadFile(filepath.Join(s.Dir, e.Name()))
		if err != nil {
			return nil, err
		}
		st := Stored{ID: strings.TrimSuffix(e.Name(), ".json"), Received: fi.ModTime().Unix()}
		if json.Unmarshal(b, &st.Report) == nil {
			out = append(out, st)
		}
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Received != out[j].Received {
			return out[i].Received < out[j].Received
		}
		return out[i].ID < out[j].ID
	})
	return out, nil
}

// Provider mounts the reports at /v1/reports.
type Provider struct {
	Store *Store
	// Token reads the reports. Without one, nobody can.
	Token string
}

func (p *Provider) Register(app *nimbus.App) error { return nil }

func (p *Provider) Boot(app *nimbus.App) error {
	in := app.Router.Group("", middleware.RateLimit(perHour, time.Hour, middleware.ClientIP))
	in.Post("/v1/reports", p.take)
	app.Router.Group("", middleware.RateLimit(600, time.Hour, middleware.ClientIP)).Get("/v1/reports", p.list)
	return nil
}

func fail(c *nhttp.Context, code int, why string) error {
	return c.JSON(code, map[string]string{"error": why})
}

func (p *Provider) take(c *nhttp.Context) error {
	body, err := io.ReadAll(http.MaxBytesReader(c.Response, c.Request.Body, MaxBody))
	if err != nil {
		return fail(c, http.StatusRequestEntityTooLarge, "too long")
	}
	r, err := Parse(body)
	if err != nil {
		return fail(c, http.StatusBadRequest, err.Error())
	}
	id, err := p.Store.Add(r)
	switch {
	case errors.Is(err, ErrFull):
		return fail(c, http.StatusInsufficientStorage, err.Error())
	case err != nil:
		return err
	}
	return c.JSON(http.StatusAccepted, map[string]string{"id": id})
}

func (p *Provider) list(c *nhttp.Context) error {
	given, ok := strings.CutPrefix(c.Request.Header.Get("Authorization"), "Bearer ")
	if !ok || p.Token == "" || subtle.ConstantTimeCompare([]byte(given), []byte(p.Token)) != 1 {
		return fail(c, http.StatusUnauthorized, "a token is needed")
	}
	since, _ := strconv.ParseInt(c.Request.URL.Query().Get("since"), 10, 64)
	all, err := p.Store.Since(since)
	if err != nil {
		return err
	}
	c.Response.Header().Set("Content-Type", "application/x-ndjson")
	c.Response.Header().Set("Cache-Control", "no-store")
	e := json.NewEncoder(c.Response)
	for _, s := range all {
		if err := e.Encode(s); err != nil {
			return nil // the reader left
		}
	}
	return nil
}
