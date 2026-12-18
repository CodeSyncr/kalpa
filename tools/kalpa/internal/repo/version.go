package repo

// CompareVersions orders upstream version strings: -1 if a is older than b,
// 0 if they are the same, 1 if newer. Runs of digits compare as numbers and
// runs of letters as text, so 0.10 > 0.9 and 1.2a > 1.2; other characters
// only separate runs. A version that runs out first is the older one, and at
// the same place a number beats letters. Pre-release suffixes aren't special:
// 1.0rc1 sorts after 1.0.
func CompareVersions(a, b string) int {
	for {
		a, b = skipSeparators(a), skipSeparators(b)
		if a == "" || b == "" {
			switch {
			case a == "" && b == "":
				return 0
			case a == "":
				return -1
			default:
				return 1
			}
		}
		ra, restA, numA := run(a)
		rb, restB, numB := run(b)
		switch {
		case numA && !numB:
			return 1
		case !numA && numB:
			return -1
		case numA:
			ra, rb = trimZeros(ra), trimZeros(rb)
			if len(ra) != len(rb) {
				if len(ra) < len(rb) {
					return -1
				}
				return 1
			}
		}
		if ra != rb {
			if ra < rb {
				return -1
			}
			return 1
		}
		a, b = restA, restB
	}
}

// Newer reports whether m is a later build than o: a newer version, or the
// same version with a higher release.
func (m *Meta) Newer(o *Meta) bool {
	if c := CompareVersions(m.Version, o.Version); c != 0 {
		return c > 0
	}
	return m.Release > o.Release
}

func isDigit(c byte) bool  { return c >= '0' && c <= '9' }
func isLetter(c byte) bool { return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' }

func skipSeparators(s string) string {
	for s != "" && !isDigit(s[0]) && !isLetter(s[0]) {
		s = s[1:]
	}
	return s
}

// run splits off the leading run of digits or of letters.
func run(s string) (string, string, bool) {
	num := isDigit(s[0])
	i := 0
	for i < len(s) && (num && isDigit(s[i]) || !num && isLetter(s[i])) {
		i++
	}
	return s[:i], s[i:], num
}

func trimZeros(s string) string {
	for len(s) > 1 && s[0] == '0' {
		s = s[1:]
	}
	return s
}
