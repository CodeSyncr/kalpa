package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net/http"
	"os"
	"sort"
	"strings"
	"time"
	"unicode"
)

// What server/reports hands out: one of these a line.
type storedReport struct {
	ID       string `json:"id"`
	Received int64  `json:"received"`
	Report   struct {
		Kind, Image, Version, Arch, Kernel, Vendor, Product, Reason, Log string
		Firmware, Units                                                  []string
		Devices                                                          []struct{ Bus, ID, Class string }
	} `json:"report"`
}

// problem is one thing to fix, and who has it.
type problem struct {
	what     string
	reports  int
	machines map[string]bool
	versions map[string]bool
	last     storedReport
}

// plain is s with nothing in it a terminal acts on: reports come from strangers.
func plain(s string) string {
	return strings.Map(func(r rune) rune {
		if r == '\n' || r == '\t' || unicode.IsPrint(r) {
			return r
		}
		return -1
	}, s)
}

// problems groups reports by what is wrong, the most reported first.
func problems(all []storedReport) []*problem {
	by := map[string]*problem{}
	for _, s := range all {
		r := s.Report
		var what []string
		switch r.Kind {
		case "crash":
			what = append(what, "crash     "+r.Reason)
		case "update":
			what = append(what, "update    "+r.Reason+" didn't start")
		}
		for _, f := range r.Firmware {
			what = append(what, "firmware  "+f)
		}
		for _, d := range r.Devices {
			what = append(what, fmt.Sprintf("driver    %s %s (class %s)", d.Bus, d.ID, d.Class))
		}
		for _, u := range r.Units {
			what = append(what, "service   "+u)
		}
		for _, w := range what {
			p := by[w]
			if p == nil {
				p = &problem{what: w, machines: map[string]bool{}, versions: map[string]bool{}}
				by[w] = p
			}
			p.reports++
			p.machines[strings.TrimSpace(r.Vendor+" "+r.Product)] = true
			p.versions[r.Version] = true
			if s.Received >= p.last.Received {
				p.last = s
			}
		}
	}
	out := make([]*problem, 0, len(by))
	for _, p := range by {
		out = append(out, p)
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].reports != out[j].reports {
			return out[i].reports > out[j].reports
		}
		return out[i].what < out[j].what
	})
	return out
}

func keys(m map[string]bool) string {
	out := make([]string, 0, len(m))
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return strings.Join(out, ", ")
}

func fetchReports(server, token string, since int64) ([]storedReport, error) {
	req, err := http.NewRequest(http.MethodGet, fmt.Sprintf("%s/reports?since=%d", strings.TrimRight(server, "/"), since), nil)
	if err != nil {
		return nil, err
	}
	h := req.URL.Hostname()
	if req.URL.Scheme != "https" && h != "localhost" && h != "127.0.0.1" {
		return nil, fmt.Errorf("%s isn't https: the token would be readable on the way", server)
	}
	req.Header.Set("Authorization", "Bearer "+token)
	res, err := (&http.Client{Timeout: time.Minute}).Do(req)
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("%s: %s", server, res.Status)
	}
	var out []storedReport
	sc := bufio.NewScanner(res.Body)
	sc.Buffer(nil, 1<<20)
	for sc.Scan() {
		var s storedReport
		if err := json.Unmarshal(sc.Bytes(), &s); err != nil {
			return nil, err
		}
		out = append(out, s)
	}
	return out, sc.Err()
}

// kalpa reports: what devices say is wrong (docs/adr/0054-reports-and-automatic-updates.md).
func cmdReports(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("reports", flag.ContinueOnError)
	server := fs.String("server", os.Getenv("KALPA_SERVER"), "update server, with its /v1 (default: $KALPA_SERVER)")
	days := fs.Int("days", 30, "how far back")
	pos, err := parse(fs, args)
	if err != nil {
		return err
	}
	token := os.Getenv("KALPA_REPORTS_TOKEN")
	if len(pos) > 1 || *server == "" || token == "" {
		return errors.New("usage: KALPA_REPORTS_TOKEN=... kalpa reports [--server URL/v1] [--days N] [ID]")
	}
	all, err := fetchReports(*server, token, time.Now().AddDate(0, 0, -*days).Unix())
	if err != nil {
		return err
	}
	if len(pos) == 1 {
		for _, s := range all {
			if strings.HasPrefix(s.ID, pos[0]) {
				log := s.Report.Log
				s.Report.Log = ""
				b, _ := json.MarshalIndent(s, "", "  ")
				fmt.Fprintf(stdout, "%s\n%s", plain(string(b)), plain(log))
				return nil
			}
		}
		return fmt.Errorf("no report %s in the last %d days", pos[0], *days)
	}
	found := problems(all)
	fmt.Fprintf(stdout, "%d report(s) in %d days, %d problem(s)\n", len(all), *days, len(found))
	for _, p := range found {
		fmt.Fprintf(stdout, "\n%4d  %s\n      on %s\n      in %s; latest %.12s\n", p.reports, plain(p.what), plain(keys(p.machines)), plain(keys(p.versions)), p.last.ID)
	}
	return nil
}
