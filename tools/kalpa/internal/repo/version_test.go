package repo

import "testing"

func TestCompareVersions(t *testing.T) {
	for _, c := range []struct {
		a, b string
		want int
	}{
		{"0.2.0", "0.1.0", 1},
		{"0.10", "0.9", 1},
		{"1.2", "1.2", 0},
		{"1.02", "1.2", 0},
		{"1.2.1", "1.2", 1},
		{"1.2a", "1.2", 1},
		{"1.2b", "1.2a", 1},
		{"2.54.5", "2.54.10", -1},
		{"1", "0.99", 1},
		{"7.3.5", "7.3.5", 0},
		{"20231016", "20230920", 1},
		{"1.2", "1.a", 1},
	} {
		if got := CompareVersions(c.a, c.b); got != c.want {
			t.Errorf("CompareVersions(%q, %q) = %d, want %d", c.a, c.b, got, c.want)
		}
		if got := CompareVersions(c.b, c.a); got != -c.want {
			t.Errorf("CompareVersions(%q, %q) = %d, want %d", c.b, c.a, got, -c.want)
		}
	}
}

func TestNewer(t *testing.T) {
	// The bug this fixes: 0.1.0-3 was picked over 0.2.0-1.
	if !(&Meta{Version: "0.2.0", Release: 1}).Newer(&Meta{Version: "0.1.0", Release: 3}) {
		t.Error("0.2.0-1 should be newer than 0.1.0-3")
	}
	if !(&Meta{Version: "0.1.0", Release: 3}).Newer(&Meta{Version: "0.1.0", Release: 2}) {
		t.Error("0.1.0-3 should be newer than 0.1.0-2")
	}
	if (&Meta{Version: "0.1.0", Release: 2}).Newer(&Meta{Version: "0.1.0", Release: 2}) {
		t.Error("a build isn't newer than itself")
	}
}
