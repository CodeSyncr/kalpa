// Command mig writes the user-side header for a Mach interface (.defs)
// file: the declarations of the calls a program makes, as Apple's MIG
// writes them into the SDK (xnu's libsyscall/xcodescripts/
// mach_install_mig.sh). Apple's MIG is in bootstrap_cmds, which ADR-A004
// doesn't cover, so the Anuvad SDK makes these headers with this instead,
// from xnu's .defs files. It writes the prototypes only, not MIG's
// message structures, which only MIG's own generated code uses.
//
//	mig [-cc CC] [-D NAME]... [-I DIR]... -header OUT.h IN.defs
//
// The .defs file goes through the C preprocessor first, as MIG does.
package main

import (
	"bytes"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"unicode"
)

type list []string

func (l *list) String() string     { return strings.Join(*l, " ") }
func (l *list) Set(s string) error { *l = append(*l, s); return nil }

func main() {
	cc := flag.String("cc", "cc", "the C compiler, to preprocess with")
	header := flag.String("header", "", "the header to write")
	target := flag.String("target", "", "the clang target to preprocess for (xnu's headers accept only Darwin's CPUs)")
	var defines, includes list
	flag.Var(&defines, "D", "a preprocessor definition")
	flag.Var(&includes, "I", "an include directory")
	flag.Parse()
	if *header == "" || flag.NArg() != 1 {
		fmt.Fprintln(os.Stderr, "usage: mig [-cc CC] [-target TRIPLE] [-D NAME]... [-I DIR]... -header OUT.h IN.defs")
		os.Exit(2)
	}
	in := flag.Arg(0)
	args := []string{"-E", "-P", "-x", "c"}
	if *target != "" {
		args = append(args, "-target", *target)
	}
	for _, d := range defines {
		args = append(args, "-D"+d)
	}
	for _, i := range includes {
		args = append(args, "-I"+i)
	}
	args = append(args, in)
	cmd := exec.Command(*cc, args...)
	cmd.Stderr = os.Stderr
	src, err := cmd.Output()
	if err != nil {
		fmt.Fprintf(os.Stderr, "mig: preprocessing %s: %v\n", in, err)
		os.Exit(1)
	}
	p := &parser{toks: tokenize(string(src)), types: map[string]*mtype{}}
	if err := p.parse(); err != nil {
		fmt.Fprintf(os.Stderr, "mig: %s: %v\n", in, err)
		os.Exit(1)
	}
	name := strings.TrimSuffix(filepath.Base(in), ".defs")
	if p.subsystem == "" {
		p.subsystem = name
	}
	if err := os.WriteFile(*header, p.write(name), 0o644); err != nil {
		fmt.Fprintln(os.Stderr, "mig:", err)
		os.Exit(1)
	}
}

// ---- Tokens ----

func tokenize(s string) []string {
	var toks []string
	for i := 0; i < len(s); {
		c := rune(s[i])
		switch {
		case unicode.IsSpace(c):
			i++
		case c == '"':
			j := strings.IndexByte(s[i+1:], '"')
			if j < 0 {
				j = len(s) - i - 1
			}
			toks = append(toks, s[i:i+j+2])
			i += j + 2
		case c == '<' && len(toks) > 0 && isImport(toks[len(toks)-1]):
			j := strings.IndexByte(s[i:], '>')
			toks = append(toks, s[i:i+j+1])
			i += j + 1
		case c == '_' || unicode.IsLetter(c) || unicode.IsDigit(c):
			j := i
			for j < len(s) && (s[j] == '_' || unicode.IsLetter(rune(s[j])) || unicode.IsDigit(rune(s[j]))) {
				j++
			}
			toks = append(toks, s[i:j])
			i = j
		default:
			toks = append(toks, s[i:i+1])
			i++
		}
	}
	return toks
}

func isImport(t string) bool {
	t = strings.ToLower(t)
	return t == "import" || t == "uimport" || t == "simport"
}

// ---- Types ----

type kind int

const (
	scalar    kind = iota
	varArray       // array[] (out of line) or array[*:N] (in line)
	fixed          // array[N]: a C array
	structure      // struct[N]: a C struct
	cstring        // c_string[N] or c_string[*:N]
)

type mtype struct {
	kind   kind
	ool    bool // out of line: the kernel allocates what comes back
	poly   bool // a port whose disposition travels with it
	inPoly bool // MACH_MSG_TYPE_PORT_*: polymorphic when sent, the sender picking
	ctype  string
	cuser  string
}

func (t *mtype) userType(name string) string {
	switch {
	case t.cuser != "":
		return t.cuser
	case t.ctype != "":
		return t.ctype
	}
	return name
}

// ---- Parsing ----

type arg struct {
	kind  string // in, out, inout, requestport, ...
	name  string
	tname string
	t     *mtype
	flags map[string]bool
}

type routine struct {
	simple bool
	name   string
	args   []arg
}

type parser struct {
	toks       []string
	pos        int
	types      map[string]*mtype
	subsystem  string
	userprefix string
	imports    []string
	routines   []routine
}

func (p *parser) peek() string {
	if p.pos < len(p.toks) {
		return p.toks[p.pos]
	}
	return ""
}

func (p *parser) next() string {
	t := p.peek()
	p.pos++
	return t
}

func (p *parser) expect(t string) error {
	if got := p.next(); got != t {
		return fmt.Errorf("expected %q, found %q (token %d)", t, got, p.pos)
	}
	return nil
}

// skipTo moves past the next t at this nesting level.
func (p *parser) skipTo(t string) {
	depth := 0
	for p.pos < len(p.toks) {
		c := p.next()
		switch c {
		case "(", "[":
			depth++
		case ")", "]":
			depth--
		}
		if c == t && depth <= 0 {
			return
		}
	}
}

func (p *parser) parse() error {
	for p.pos < len(p.toks) {
		switch kw := strings.ToLower(p.next()); kw {
		case ";":
		case "subsystem":
			for strings.EqualFold(p.peek(), "KernelServer") || strings.EqualFold(p.peek(), "KernelUser") {
				p.next()
			}
			p.subsystem = p.next()
			p.skipTo(";")
		case "import", "uimport":
			p.imports = append(p.imports, p.next())
			p.skipTo(";")
		case "simport", "serverprefix", "serverdemux", "rcsid", "waittime", "msgoption", "msgtype", "skip":
			p.skipTo(";")
		case "userprefix":
			p.userprefix = p.next()
			p.skipTo(";")
		case "type":
			name := p.next()
			if err := p.expect("="); err != nil {
				return err
			}
			t, err := p.typeSpec()
			if err != nil {
				return err
			}
			p.types[name] = t
		case "routine", "simpleroutine":
			r, err := p.routine(kw == "simpleroutine")
			if err != nil {
				return err
			}
			p.routines = append(p.routines, r)
		default:
			return fmt.Errorf("unexpected %q (token %d)", kw, p.pos)
		}
	}
	return nil
}

// typeSpec reads a type's definition and its annotations, through the ';'
// or up to the ',' or ')' that ends a routine's argument.
func (p *parser) typeSpec() (*mtype, error) {
	t := &mtype{}
	ool := false
	if p.peek() == "^" {
		p.next()
		ool = true
	}
	switch w := p.next(); strings.ToLower(w) {
	case "array":
		if err := p.expect("["); err != nil {
			return nil, err
		}
		switch p.peek() {
		case "]":
			t.kind, t.ool = varArray, true
		case "*":
			t.kind = varArray
		default:
			t.kind = fixed
		}
		p.skipTo("]")
		if err := p.expect("of"); err != nil {
			return nil, err
		}
		if _, err := p.typeSpec0(); err != nil {
			return nil, err
		}
	case "struct":
		t.kind = structure
		p.skipTo("]")
		if err := p.expect("of"); err != nil {
			return nil, err
		}
		if _, err := p.typeSpec0(); err != nil {
			return nil, err
		}
	case "c_string":
		t.kind = cstring
		p.skipTo("]")
	case "(":
		// (MACH_MSG_TYPE_..., size[, dealloc])
		for p.peek() != ")" && p.pos < len(p.toks) {
			if strings.EqualFold(p.next(), "polymorphic") {
				t.poly = true
			}
		}
		p.next()
	case "polymorphic":
		t.poly = true
	default:
		if strings.HasPrefix(w, "MACH_MSG_TYPE_") {
			t.inPoly = w == "MACH_MSG_TYPE_PORT_SEND" || w == "MACH_MSG_TYPE_PORT_SEND_ONCE" || w == "MACH_MSG_TYPE_PORT_RECEIVE"
			break
		}
		base, ok := p.types[w]
		if !ok {
			return nil, fmt.Errorf("unknown type %q (token %d)", w, p.pos)
		}
		// An alias is shaped like its base, but MIG names its C type after the alias.
		*t = *base
		t.ctype, t.cuser = "", ""
	}
	if ool {
		t.ool = true
	}
	// polymorphic|MACH_MSG_TYPE_...: the default disposition.
	for p.peek() == "|" {
		p.next()
		p.next()
	}
	// Annotations, to the end of the declaration.
	for {
		switch w := strings.ToLower(p.peek()); w {
		case ";", ",", ")", "":
			return t, nil
		case "ctype", "cusertype", "cservertype":
			p.next()
			if err := p.expect(":"); err != nil {
				return nil, err
			}
			name := p.next()
			for p.peek() == "*" {
				name += " " + p.next()
			}
			if w == "ctype" {
				t.ctype = name
			} else if w == "cusertype" {
				t.cuser = name
			}
		case "intran", "outtran", "destructor", "intranpayload":
			p.next()
			if err := p.expect(":"); err != nil {
				return nil, err
			}
			// type function(type): to the closing parenthesis.
			p.skipTo(")")
		default:
			return nil, fmt.Errorf("unexpected %q in a type (token %d)", w, p.pos)
		}
	}
}

// typeSpec0 reads the element type of an array or structure.
func (p *parser) typeSpec0() (*mtype, error) {
	switch p.peek() {
	case "(":
		p.next()
		p.skipTo(")")
		return &mtype{}, nil
	}
	w := p.next()
	if strings.HasPrefix(w, "MACH_MSG_TYPE_") || strings.EqualFold(w, "polymorphic") {
		return &mtype{}, nil
	}
	if t, ok := p.types[w]; ok {
		return t, nil
	}
	return nil, fmt.Errorf("unknown element type %q (token %d)", w, p.pos)
}

var argKinds = map[string]bool{
	"in": true, "out": true, "inout": true, "requestport": true, "replyport": true, "sreplyport": true,
	"ureplyport": true, "waittime": true, "msgoption": true, "msgseqno": true, "serveraudittoken": true,
	"serversectoken": true, "servercontext": true, "serverimpl": true, "userimpl": true,
}

func (p *parser) routine(simple bool) (routine, error) {
	r := routine{simple: simple, name: p.userprefix + p.next()}
	if err := p.expect("("); err != nil {
		return r, err
	}
	for p.peek() != ")" {
		if p.peek() == ";" {
			p.next()
			continue
		}
		a := arg{kind: "in", flags: map[string]bool{}}
		if k := strings.ToLower(p.peek()); argKinds[k] {
			a.kind = k
			p.next()
		}
		a.name = p.next()
		if err := p.expect(":"); err != nil {
			return r, err
		}
		if p.peek() == "^" || strings.EqualFold(p.peek(), "array") || strings.EqualFold(p.peek(), "c_string") {
			return r, fmt.Errorf("%s: an unnamed type for %s", r.name, a.name)
		}
		a.tname = p.next()
		if p.peek() == "=" {
			p.next()
			t, err := p.typeSpec()
			if err != nil {
				return r, err
			}
			p.types[a.tname] = t
			a.t = t
		} else {
			t, ok := p.types[a.tname]
			if !ok {
				return r, fmt.Errorf("%s: unknown type %q", r.name, a.tname)
			}
			// Annotations given here apply to this argument.
			copy := *t
			a.t = &copy
			if err := p.annotations(a.t); err != nil {
				return r, err
			}
		}
		for p.peek() == "," {
			p.next()
			flag := strings.ToLower(p.next())
			a.flags[flag] = true
			if p.peek() == "[" {
				p.skipTo("]")
			}
		}
		r.args = append(r.args, a)
		if p.peek() == ";" {
			p.next()
		}
	}
	p.next()
	p.skipTo(";")
	return r, nil
}

func (p *parser) annotations(t *mtype) error {
	for {
		switch w := strings.ToLower(p.peek()); w {
		case "ctype", "cusertype", "cservertype":
			p.next()
			if err := p.expect(":"); err != nil {
				return err
			}
			name := p.next()
			if w == "ctype" {
				t.ctype = name
			} else if w == "cusertype" {
				t.cuser = name
			}
		default:
			return nil
		}
	}
}

// ---- Writing ----

// userArgs is the routine's parameter list as a program calls it.
func (r *routine) userArgs() []string {
	var out []string
	for _, a := range r.args {
		switch a.kind {
		case "sreplyport", "msgseqno", "serveraudittoken", "serversectoken", "servercontext", "serverimpl":
			continue
		}
		back := a.kind == "out" || a.kind == "inout"
		ref := ""
		switch {
		case !back:
		case a.t.kind == scalar || a.t.kind == structure:
			ref = "*"
		case a.t.kind == varArray && a.t.ool:
			ref = "*"
		}
		cnst := ""
		if a.flags["const"] {
			cnst = "const "
		}
		out = append(out, fmt.Sprintf("%s%s %s%s", cnst, a.t.userType(a.tname), ref, a.name))
		if a.t.poly || (a.t.inPoly && !back) {
			pref := ""
			if back {
				pref = "*"
			}
			out = append(out, fmt.Sprintf("mach_msg_type_name_t %s%sPoly", pref, a.name))
		}
		if a.t.kind == varArray && !a.flags["samecount"] {
			cref := ""
			if back {
				cref = "*"
			}
			out = append(out, fmt.Sprintf("mach_msg_type_number_t %s%sCnt", cref, a.name))
		}
	}
	return out
}

func (p *parser) write(name string) []byte {
	var b bytes.Buffer
	guard := "_" + p.subsystem + "_user_"
	fmt.Fprintf(&b, "/* Made by anuvad/sdk/mig from xnu's %s.defs: the calls of\n", name)
	fmt.Fprintf(&b, " * the %s interface, as MIG declares them for a program. */\n", p.subsystem)
	fmt.Fprintf(&b, "#ifndef\t%s\n#define\t%s\n\n", guard, guard)
	for _, h := range []string{"string.h", "mach/ndr.h", "mach/boolean.h", "mach/kern_return.h", "mach/notify.h",
		"mach/mach_types.h", "mach/message.h", "mach/mig_errors.h", "mach/port.h"} {
		fmt.Fprintf(&b, "#include <%s>\n", h)
	}
	fmt.Fprintf(&b, "\n/* BEGIN MIG_STRNCPY_ZEROFILL CODE */\n\n#if defined(__has_include)\n#if __has_include(<mach/mig_strncpy_zerofill_support.h>)\n#ifndef USING_MIG_STRNCPY_ZEROFILL\n#define USING_MIG_STRNCPY_ZEROFILL\n#endif\n#ifndef __MIG_STRNCPY_ZEROFILL_FORWARD_TYPE_DECLS__\n#define __MIG_STRNCPY_ZEROFILL_FORWARD_TYPE_DECLS__\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n#ifndef __MIG_STRNCPY_ZEROFILL_FORWARD_TYPE_DECLS_CSTRING_ATTR\n#define __MIG_STRNCPY_ZEROFILL_FORWARD_TYPE_DECLS_CSTRING_COUNTEDBY_ATTR(C) __unsafe_indexable\n#endif\n\textern int mig_strncpy_zerofill(char * dest, const char * src, int len) __attribute__((weak_import));\n#ifdef __cplusplus\n}\n#endif\n#endif /* __MIG_STRNCPY_ZEROFILL_FORWARD_TYPE_DECLS__ */\n#endif /* __has_include(<mach/mig_strncpy_zerofill_support.h>) */\n#endif /* __has_include */\n\n/* END MIG_STRNCPY_ZEROFILL CODE */\n\n")
	fmt.Fprintf(&b, "#ifdef AUTOTEST\n#ifndef FUNCTION_PTR_T\n#define FUNCTION_PTR_T\ntypedef void (*function_ptr_t)(mach_port_t, char *, mach_msg_type_number_t);\ntypedef struct {\n        char            * name;\n        function_ptr_t  function;\n} function_table_entry;\ntypedef function_table_entry   *function_table_t;\n#endif /* FUNCTION_PTR_T */\n#endif /* AUTOTEST */\n\n")
	fmt.Fprintf(&b, "#ifndef\t%s_MSG_COUNT\n#define\t%s_MSG_COUNT\t%d\n#endif\t/* %s_MSG_COUNT */\n\n", p.subsystem, p.subsystem, len(p.routines), p.subsystem)
	fmt.Fprintf(&b, "#include <Availability.h>\n")
	for _, h := range p.imports {
		fmt.Fprintf(&b, "#include %s\n", h)
	}
	fmt.Fprintf(&b, "\n#ifdef __BeforeMigUserHeader\n__BeforeMigUserHeader\n#endif /* __BeforeMigUserHeader */\n\n#include <sys/cdefs.h>\n__BEGIN_DECLS\n\n")
	for _, r := range p.routines {
		what := "Routine"
		if r.simple {
			what = "SimpleRoutine"
		}
		fmt.Fprintf(&b, "\n/* %s %s */\n#ifdef\tmig_external\nmig_external\n#else\nextern\n#endif\t/* mig_external */\nkern_return_t %s\n(\n", what, r.name, r.name)
		args := r.userArgs()
		for i, a := range args {
			sep := ","
			if i == len(args)-1 {
				sep = ""
			}
			fmt.Fprintf(&b, "\t%s%s\n", a, sep)
		}
		fmt.Fprintf(&b, ");\n")
	}
	fmt.Fprintf(&b, "\n__END_DECLS\n\n#ifdef __AfterMigUserHeader\n__AfterMigUserHeader\n#endif /* __AfterMigUserHeader */\n\n#endif\t /* _%s_user_ */\n", p.subsystem)
	return b.Bytes()
}
