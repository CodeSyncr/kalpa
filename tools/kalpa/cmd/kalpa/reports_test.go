package main

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestProblemsAreGroupedAcrossMachines(t *testing.T) {
	var all []storedReport
	for _, l := range []string{
		`{"id":"a","received":1,"report":{"kind":"hardware","version":"1","vendor":"Valve","product":"Jupiter","firmware":["x.bin"],"devices":[{"bus":"pci","id":"14c3:0616","class":"028000"}]}}`,
		`{"id":"b","received":2,"report":{"kind":"hardware","version":"2","vendor":"ASUS","product":"Ally","firmware":["x.bin"]}}`,
		`{"id":"c","received":3,"report":{"kind":"crash","version":"2","vendor":"ASUS","product":"Ally","reason":"Kernel panic"}}`,
	} {
		var s storedReport
		if err := json.Unmarshal([]byte(l), &s); err != nil {
			t.Fatal(err)
		}
		all = append(all, s)
	}
	p := problems(all)
	if len(p) != 3 || p[0].what != "firmware  x.bin" || p[0].reports != 2 || keys(p[0].machines) != "ASUS Ally, Valve Jupiter" || p[0].last.ID != "b" {
		t.Errorf("%+v", p[0])
	}
}

func TestReportsCannotDriveTheTerminal(t *testing.T) {
	if got := plain("a\x1b[2J\u009bb\n"); strings.ContainsAny(got, "\x1b\u009b") {
		t.Errorf("%q", got)
	}
}

func TestTheTokenOnlyGoesOutEncrypted(t *testing.T) {
	if _, err := fetchReports("http://kalpa.example/v1", "t", 0); err == nil || !strings.Contains(err.Error(), "https") {
		t.Error(err)
	}
}
