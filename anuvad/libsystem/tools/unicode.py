#!/usr/bin/env python3
"""Writes src/unicode.h: character classes, screen widths and simple case
mappings for code points from U+0080 up, for libSystem's UTF-8 locales.

    python3 tools/unicode.py > src/unicode.h

The data is the Unicode Character Database as Python's unicodedata module
has it (its version is recorded in the output); the class rules are the
usual POSIX ones, written here."""
import sys
import unicodedata as ud

A, C, D, G, L, P, S, U, X, B, R = (0x100, 0x200, 0x400, 0x800, 0x1000, 0x2000, 0x4000,
                                   0x8000, 0x10000, 0x20000, 0x40000)
SW0, SW1, SW2 = 0x20000000, 0x40000000, 0x80000000
NO_BREAK = {0x00A0, 0x2007, 0x202F}


def bits(c):
    ch = chr(c)
    cat = ud.category(ch)
    if cat in ('Cs', 'Cn'):
        return 0
    v = 0
    if cat[0] == 'L' or cat == 'Nl':
        v |= A
    if cat == 'Lu':
        v |= U
    if cat == 'Ll':
        v |= L
    if cat in ('Zl', 'Zp') or (cat == 'Zs' and c not in NO_BREAK):
        v |= S
    if cat == 'Zs' and c not in NO_BREAK:
        v |= B
    if cat == 'Cc' or cat in ('Zl', 'Zp'):
        v |= C
    if cat[0] in 'PS':
        v |= P
    if cat not in ('Cc', 'Zl', 'Zp'):
        v |= R
        if not v & S:
            v |= G
        if cat in ('Mn', 'Me', 'Cf') or c == 0x200B:
            v |= SW0
        elif ud.east_asian_width(ch) in ('W', 'F'):
            v |= SW2
        else:
            v |= SW1
    return v


def ranges():
    out = []
    for c in range(0x80, 0x110000):
        v = bits(c)
        if out and out[-1][2] == v and out[-1][1] == c - 1:
            out[-1][1] = c
        else:
            out.append([c, c, v])
    return [r for r in out if r[2]]


def mapping(f):
    pairs = []
    for c in range(0x80, 0x110000):
        ch = chr(c)
        if ud.category(ch) in ('Cs', 'Cn'):
            continue
        m = f(ch)
        if len(m) == 1 and ord(m) != c:
            pairs.append((c, ord(m)))
    return pairs


def main():
    w = sys.stdout.write
    w('/* Written by tools/unicode.py from Unicode %s; don\'t edit. */\n\n' % ud.unidata_version)
    w('static const struct uni_range { uint32_t lo, hi, bits; } uni_ranges[] = {\n')
    for lo, hi, v in ranges():
        w('\t{0x%x, 0x%x, 0x%x},\n' % (lo, hi, v))
    w('};\n\n')
    w('struct uni_map {\n\tuint32_t from, to;\n};\n\n')
    for name, f in (('uni_upper', str.upper), ('uni_lower', str.lower)):
        w('static const struct uni_map %s[] = {\n' % name)
        for a, b in mapping(f):
            w('\t{0x%x, 0x%x},\n' % (a, b))
        w('};\n\n')


main()
