#!/usr/bin/env python3
"""mathacc: how accurate libSystem's math functions are (those A2 step 2
added, and the ones from LLVM's libc that A1 did), through Anuvad and on a
Mac, against exact answers (ADR-A006).

Runs mathcalc3 (mathcalc3.c, built on the Mac by build-on-mac.sh) on the
same inputs on the Mac and through Anuvad (arm64, in a Linux container), and
measures how far each result is from the true value, computed with mpmath at
256 bits, in units in the last place (of a double, or of a float for the
float functions). An input passes when Anuvad's result is within 1 unit of
the true value, or no more than 1 unit further from it than the Mac's; for
the long tail that comes from musl (ADR-A006: erfc, lgamma and the Bessel
functions, where every library loses accuracy near the functions' zeros and
for large orders), when it is within the bound LISTED gives, musl's worst
measured here (so the check catches a change for the worse). When
the true value is a NaN or an infinity Anuvad's must be too, and a zero's
sign, and answers that hang on signed zeros (atan2 and pow of a zero, poles
of tgamma and tanpi), must match the Mac's. Special inputs and the
floating-point flags are mathtest2's.

On Intel (ARCH=x86_64) it also measures the 80-bit long double functions.
Those are judged against the true values alone, within 1 unit unless LISTED_L
says otherwise: the Mac's results come through Rosetta, whose x87 emulation is
wrong for some of them (tanl of large arguments, log1pl of tiny ones), so they
are shown but not used. Anuvad's Intel side runs under QEMU's user-mode
emulator, whose x87 is exact, not under Docker's Rosetta.

usage: mathacc.py [N]   (N inputs per function; default 2000)
  ARCH picks the CPU (arm64, the default, or x86_64); ROOT names Anuvad's
  root in out/anuvad-test/a1 (default s3-root; on Intel, ROOT-x86_64); ONLY
  picks functions by name; MAC_ONLY=1 measures only the Mac's (no Docker;
  for checking the true values). Needs mpmath and Docker; run it on the Mac.
"""
import math
import os
import random
import struct
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor

import mpmath
from mpmath import mpf

REPO = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', '..'))
A1 = os.path.join(REPO, 'out/anuvad-test/a1')
A2 = os.path.join(REPO, 'out/anuvad-test/a2')
ROOT = os.environ.get('ROOT', 's3-root')
ARCH = os.environ.get('ARCH', 'arm64')
N = int(sys.argv[1]) if len(sys.argv) > 1 else 2000
PREC = 256
mpmath.mp.prec = PREC

# p: significand bits; emin, emax: exponents of the smallest and largest
# normal numbers.
FMT = {'d': (53, -1022, 1023), 'f': (24, -126, 127), 'l': (64, -16382, 16383)}

# name, number in mathcalc3, format, kind of inputs
FUNCS = [(n, i, 'd', k) for i, (n, k) in enumerate([
    ('acos', 'unit'), ('asin', 'unit'), ('atan', 'wide'), ('tan', 'tan'), ('expm1', 'exp'), ('log1p', 'log1p'),
    ('sqrt', 'pos'), ('cbrt', 'wide'), ('acosh', 'acosh'), ('asinh', 'wide'), ('atanh', 'unit'), ('cosh', 'exp'),
    ('sinh', 'exp'), ('tanh', 'exp'), ('erf', 'erf'), ('erfc', 'erf'), ('lgamma', 'gamma'), ('tgamma', 'gamma'),
    ('j0', 'bessel'), ('j1', 'bessel'), ('y0', 'bessel'), ('y1', 'bessel'), ('__exp10', 'exp10'),
    ('__sinpi', 'pi'), ('__cospi', 'pi'), ('__tanpi', 'pi')])]
FUNCS += [(n, 30 + i, 'f', k) for i, (n, k) in enumerate([
    ('erff', 'erf'), ('erfcf', 'erf'), ('lgammaf', 'gamma'), ('tgammaf', 'gamma'), ('__exp10f', 'exp10'),
    ('__sinpif', 'pi'), ('__cospif', 'pi'), ('__tanpif', 'pi')])]
FUNCS += [('atan2', 40, 'd', 'two'), ('pow', 41, 'd', 'pow'), ('hypot', 42, 'd', 'two'),
          ('jn', 43, 'd', 'jn'), ('yn', 44, 'd', 'jn')]
# LLVM's, from A1
FUNCS += [(n, 80 + i, 'd', k) for i, (n, k) in enumerate([
    ('exp', 'exp'), ('exp2', 'exp2'), ('log', 'pos'), ('log2', 'pos'), ('log10', 'pos'), ('sin', 'tan'), ('cos', 'tan')])]
FUNCS += [(n, 90 + i, 'f', k) for i, (n, k) in enumerate([
    ('acosf', 'unit'), ('asinf', 'unit'), ('atanf', 'wide'), ('tanf', 'tan'), ('acoshf', 'acosh'), ('asinhf', 'wide'),
    ('atanhf', 'unit'), ('coshf', 'exp'), ('sinhf', 'exp'), ('tanhf', 'exp'), ('expf', 'exp'), ('exp2f', 'exp2'),
    ('expm1f', 'exp'), ('logf', 'pos'), ('log2f', 'pos'), ('log10f', 'pos'), ('log1pf', 'log1p'), ('sinf', 'tan'),
    ('cosf', 'tan'), ('cbrtf', 'wide')])]
FUNCS += [('atan2f', 110, 'f', 'two'), ('powf', 111, 'f', 'pow'), ('hypotf', 112, 'f', 'two')]
# musl's long tail: the most units from the true value an Anuvad result may be,
# a little over the worst measured on these inputs (2,000 each, 2026-12-26).
LISTED = {'erfc': 2.5, 'lgamma': 40, 'j0': 8, 'j1': 30, 'y0': 15, 'y1': 10, 'jn': 11000, 'yn': 3300}
# Intel's 80-bit functions (all musl's, ADR-A006)
if ARCH == 'x86_64':
    FUNCS += [(n + 'l', 50 + i, 'l', k) for i, (n, k) in enumerate([
        ('acos', 'unit'), ('asin', 'unit'), ('atan', 'wide'), ('tan', 'tan'), ('acosh', 'acosh'), ('asinh', 'wide'),
        ('atanh', 'unit'), ('cosh', 'exp'), ('sinh', 'exp'), ('tanh', 'exp'), ('expm1', 'exp'), ('log1p', 'log1p'),
        ('cbrt', 'wide'), ('erf', 'erf'), ('erfc', 'erf'), ('lgamma', 'gamma'), ('tgamma', 'gamma'), ('sqrt', 'pos')])]
    FUNCS += [('atan2l', 70, 'l', 'two'), ('powl', 71, 'l', 'pow'), ('hypotl', 72, 'l', 'two')]
    FUNCS += [(n + 'l', 73 + i, 'l', k) for i, (n, k) in enumerate([
        ('exp', 'exp'), ('exp2', 'exp2'), ('log', 'pos'), ('log2', 'pos'), ('log10', 'pos'), ('sin', 'tan'), ('cos', 'tan')])]
# the most units from the true value an 80-bit result may be, where it is over
# 1: a little over the worst measured (2,000 inputs each, 2026-12-26). powl's
# grows with the size of the answer: within 1 unit for 99% of answers between
# 2^-16 and 2^16, a median of 1,000 beyond 2^4096 (its log2(x) y has some 54
# good bits); tgammal's comes from powl, for large |x|.
LISTED_L = {'acosl': 1.5, 'asinl': 1.5, 'tanl': 1.5, 'acoshl': 2.5, 'asinhl': 2.5, 'atanhl': 3, 'coshl': 2,
            'sinhl': 2.5, 'tanhl': 2.5, 'expm1l': 2, 'log1pl': 2.5, 'erfcl': 3, 'lgammal': 100, 'tgammal': 80,
            'powl': 16000, 'expl': 1.5, 'log10l': 1.5}
if os.environ.get('ONLY'):
    FUNCS = [f for f in FUNCS if f[0] in os.environ['ONLY'].split()]


# ---- inputs ----------------------------------------------------------------
rng = random.Random(20261224)


def to_float(x):
    """x rounded to a float (the largest float for what would overflow)"""
    try:
        return struct.unpack('<f', struct.pack('<f', x))[0]
    except OverflowError:
        return math.copysign(0x1.fffffep127, x)


def next_float(x, up):
    """the float after the float x, up or down"""
    if x == 0:
        return math.copysign(2.0 ** -149, 1 if up else -1)
    i = struct.unpack('<I', struct.pack('<f', x))[0]
    i += 1 if (x > 0) == up else -1
    return struct.unpack('<f', struct.pack('<I', i))[0]


def gen(fmt, kind):
    p, emin, emax = FMT[fmt]
    big = fmt == 'd'

    def rexp(lo, hi, neg=None):  # a random number with its exponent in [lo, hi]
        m = 1 + rng.getrandbits(52) / 2 ** 52
        s = rng.getrandbits(1) if neg is None else neg
        return math.ldexp(-m if s else m, rng.randint(max(lo, emin), min(hi, emax)))

    def sub():  # a subnormal
        return math.ldexp(rng.randint(1, (1 << (p - 1)) - 1), emin - p + 1) * rng.choice((1, -1))

    def near(x, k=3):  # within k units of x
        d = rng.randint(-k, k)
        if not big:
            x = to_float(x)
        for _ in range(abs(d)):
            x = math.nextafter(x, math.inf if d > 0 else -math.inf) if big else next_float(x, d > 0)
        return x

    def u(lo, hi):
        return rng.uniform(lo, hi)
    r = rng.random()
    n, b = 0, 0.0
    if kind == 'unit':  # acos, asin, atanh
        a = u(-1, 1) if r < .5 else near(rng.choice((1, -1)) * (1 - 2.0 ** -rng.randint(1, p))) if r < .75 \
            else rexp(emin, -1) if r < .9 else rexp(-3, 10)
    elif kind in ('wide', 'tan'):
        if kind == 'tan' and r < .2:
            a = near(rng.randint(1, 1 << rng.randint(1, 30)) * math.pi / 2 * rng.choice((1, -1)))
        else:
            r = rng.random()
            a = rexp(-30, 30) if r < .4 else u(-20, 20) if r < .6 else rexp(30, emax) if r < .8 \
                else rexp(emin, -30) if r < .95 else sub()
    elif kind == 'exp':  # expm1, cosh, sinh, tanh
        top = 720 if big else 92
        a = u(-top, top) if r < .5 else rexp(-40, 3) if r < .8 else rexp(emin, -40) if r < .9 else u(-30, 30)
    elif kind == 'log1p':
        a = rexp(-60, -1) if r < .4 else rexp(0, emax, neg=0) if r < .7 \
            else near(-1 + 2.0 ** -rng.randint(1, p)) if r < .85 else u(-1, 10)
    elif kind == 'pos':
        a = rexp(emin, emax, neg=0) if r < .9 else abs(sub())
    elif kind == 'acosh':
        a = 1 + rexp(-p, 5, neg=0) if r < .5 else rexp(0, emax, neg=0) if r < .8 else near(1.0)
    elif kind == 'erf':
        a = u(-6, 6) if r < .5 else u(-30, 30) if r < .7 else rexp(emin, 0) if r < .85 else rexp(0, emax)
    elif kind == 'gamma':
        top = 180 if big else 40
        if r < .3: a = u(-top, top)
        elif r < .45: a = u(0, 10)
        elif r < .6: a = -rng.randint(1, top) + rng.choice((1, -1)) * 2.0 ** -rng.randint(1, 40)
        elif r < .7: a = near(rng.choice((1.0, 2.0)) + rng.choice((1, -1)) * 2.0 ** -rng.randint(1, 50))
        elif r < .8: a = u(-20, -2)
        elif r < .9: a = rexp(emin, -1)
        else: a = rexp(8, emax, neg=0)
    elif kind == 'bessel':
        a = u(0, 50) if r < .5 else u(-50, 50) if r < .7 else rexp(emin, 0) if r < .85 else rexp(6, 30)
    elif kind == 'jn':
        n = rng.randint(-5, 50)
        a = u(0, 100) if r < .6 else u(-100, 100) if r < .8 else rexp(-30, 0) if r < .9 else rexp(7, 20)
    elif kind == 'exp2':
        lo, hi = (-1080, 1030) if big else (-155, 130)
        a = u(lo, hi) if r < .5 else float(rng.randint(lo, hi)) if r < .7 else rexp(-60, 0) if r < .9 else u(-5, 5)
    elif kind == 'exp10':
        lo, hi = (-330, 310) if big else (-46, 39)
        a = u(lo, hi) if r < .5 else float(rng.randint(lo, hi)) if r < .7 else rexp(-60, 0) if r < .9 else u(-5, 5)
    elif kind == 'pi':
        a = u(-4, 4) if r < .4 else near(rng.randint(-64, 64) / 4, 2) if r < .6 else rexp(emin, -1) if r < .75 \
            else rexp(1, 60) if r < .9 else rexp(60, emax)
    elif kind == 'two':  # atan2, hypot
        if r < .5:
            e = rng.randint(emin, emax)
            e2 = min(max(e + rng.randint(-80, 80), emin), emax)
            a, b = rexp(e2, e2), rexp(e, e)
            a, b = (a, b) if rng.random() < .5 else (b, a)
        elif r < .8: a, b = u(-10, 10), u(-10, 10)
        else: a, b = rexp(emin, emax), rexp(emin, emax)
    elif kind == 'pow':
        if r < .3: a, b = u(0, 4), u(-40, 40)
        elif r < .45: a, b = rexp(-10, 10), float(rng.randint(-30, 30))
        elif r < .6: a, b = rexp(-3, 3, neg=0), rexp(-20, 8)
        elif r < .85:  # x near 1, a large y: where LLVM 23's pow is off by up to 60 units
            a = 1.0
            while a == 1.0:
                a = to_float(1 + u(-1, 1) * 2.0 ** -rng.randint(1, 40 if big else 23)) if not big else \
                    1 + u(-1, 1) * 2.0 ** -rng.randint(1, 40)
            b = rng.choice((1, -1)) * u(1, 1070 if big else 160) / abs(math.log2(a))
        else: a, b = rexp(emin, emax, neg=0), u(-2, 2)
    if not big:
        a, b = to_float(a), to_float(b)
    return n, a, b


LP, LEMIN, LEMAX = FMT['l']


def lround(v):
    """v rounded to a long double's 64 bits (v in the normal range)"""
    with mpmath.workprec(LP):
        return mpf(v)


def gen_l(kind):
    """(0, a, b) for an 80-bit function; a and b are mpf values that are
    exactly long doubles"""
    def rexp(lo, hi, neg=None):
        m = (1 << 63) | rng.getrandbits(63)
        s = rng.getrandbits(1) if neg is None else neg
        v = mpmath.ldexp(mpf(m), rng.randint(max(lo, LEMIN), min(hi, LEMAX)) - 63)
        return -v if s else v

    def sub():
        return mpmath.ldexp(mpf(rng.randint(1, (1 << 63) - 1)), LEMIN - 63) * rng.choice((1, -1))

    def u(lo, hi):
        return lround(mpf(lo) + (mpf(hi) - lo) * rng.getrandbits(64) / mpf(2) ** 64)

    def near(x, k=3):
        x = lround(x)
        d = rng.randint(-k, k)
        for _ in range(abs(d)):
            x = x + (1 if d > 0 else -1) * mpmath.ldexp(1, int(mpmath.frexp(x)[1]) - LP)
        return x
    r = rng.random()
    b = mpf(0)
    if kind == 'unit':
        a = u(-1, 1) if r < .5 else near(rng.choice((1, -1)) * (1 - mpf(2) ** -rng.randint(1, LP))) if r < .75 \
            else rexp(LEMIN, -1) if r < .9 else rexp(-3, 10)
    elif kind in ('wide', 'tan'):
        if kind == 'tan' and r < .2:
            a = near(rng.randint(1, 1 << rng.randint(1, 40)) * mpmath.pi / 2 * rng.choice((1, -1)))
        else:
            r = rng.random()
            a = rexp(-30, 30) if r < .4 else u(-20, 20) if r < .6 else rexp(30, LEMAX) if r < .8 \
                else rexp(LEMIN, -30) if r < .95 else sub()
    elif kind == 'exp':
        a = u(-11400, 11400) if r < .5 else rexp(-70, 3) if r < .8 else rexp(LEMIN, -70) if r < .9 else u(-30, 30)
    elif kind == 'exp2':
        a = u(-16450, 16390) if r < .5 else mpf(rng.randint(-16450, 16390)) if r < .7 else rexp(-70, 0) if r < .9 \
            else u(-5, 5)
    elif kind == 'log1p':
        a = rexp(-70, -1) if r < .4 else rexp(0, LEMAX, neg=0) if r < .7 \
            else near(-1 + mpf(2) ** -rng.randint(1, LP)) if r < .85 else u(-1, 10)
    elif kind == 'pos':
        a = rexp(LEMIN, LEMAX, neg=0) if r < .9 else abs(sub())
    elif kind == 'acosh':
        a = lround(1 + rexp(-LP, 5, neg=0)) if r < .5 else rexp(0, LEMAX, neg=0) if r < .8 else near(mpf(1))
    elif kind == 'erf':
        a = u(-6, 6) if r < .5 else u(-110, 110) if r < .7 else rexp(LEMIN, 0) if r < .85 else rexp(0, LEMAX)
    elif kind == 'gamma':
        top = 1760
        if r < .3: a = u(-top, top)
        elif r < .45: a = u(0, 10)
        elif r < .6: a = lround(-rng.randint(1, top) + rng.choice((1, -1)) * mpf(2) ** -rng.randint(1, 50))
        elif r < .7: a = near(rng.choice((1, 2)) + rng.choice((1, -1)) * mpf(2) ** -rng.randint(1, 60))
        elif r < .8: a = u(-20, -2)
        elif r < .9: a = rexp(LEMIN, -1)
        else: a = rexp(8, LEMAX, neg=0)
    elif kind == 'two':
        if r < .5:
            e = rng.randint(LEMIN, LEMAX)
            e2 = min(max(e + rng.randint(-80, 80), LEMIN), LEMAX)
            a, b = rexp(e2, e2), rexp(e, e)
            a, b = (a, b) if rng.random() < .5 else (b, a)
        elif r < .8: a, b = u(-10, 10), u(-10, 10)
        else: a, b = rexp(LEMIN, LEMAX), rexp(LEMIN, LEMAX)
    elif kind == 'pow':
        if r < .3: a, b = u(0, 4), u(-40, 40)
        elif r < .45: a, b = rexp(-10, 10), mpf(rng.randint(-30, 30))
        elif r < .6: a, b = rexp(-3, 3, neg=0), rexp(-20, 8)
        elif r < .85:
            a = mpf(1)
            while a == 1:
                a = lround(1 + u(-1, 1) * mpf(2) ** -rng.randint(1, 50))
            b = lround(rng.choice((1, -1)) * u(1, 16400) / abs(mpmath.log(a, 2)))
        else: a, b = rexp(LEMIN, LEMAX, neg=0), u(-2, 2)
    return 0, a, b


def enc_l(v):
    """v, exactly a long double, as the x87's 10 bytes"""
    if v == 0:
        return bytes(10)
    s, v = int(v < 0), abs(v)
    e = int(mpmath.frexp(v)[1]) - 1
    shift = 63 - max(e, LEMIN)
    man = int(mpmath.ldexp(v, shift))
    assert mpmath.ldexp(mpf(man), -shift) == v, v
    return struct.pack('<QH', man, (s << 15) | (e + 16383 if e >= LEMIN else 0))


def value(fmt, g):
    """a result: ('nan',) | ('inf', neg) | ('num', v, neg)"""
    if fmt != 'l':
        if math.isnan(g): return ('nan',)
        if math.isinf(g): return ('inf', int(g < 0))
        return ('num', mpf(g), int(math.copysign(1, g) < 0))
    man, se = struct.unpack('<QH', g)
    s, be = se >> 15, se & 0x7fff
    if be == 0x7fff:
        return ('inf', s) if man == 1 << 63 else ('nan',)
    if be and not man >> 63:
        return ('nan',)  # an unnormal: not a number the x87 makes
    v = mpmath.ldexp(mpf(man), (be or 1) - 16383 - 63)
    return ('num', -v if s else v, s)


def show(fmt, g):
    if fmt != 'l':
        return g.hex()
    man, se = struct.unpack('<QH', g)
    return f"{se:04x}:{man:016x}"


# ---- true values -------------------------------------------------------------
def real(v):
    if isinstance(v, mpmath.mpc):
        if v.imag != 0:
            return ('nan',)
        v = v.real
    if mpmath.isnan(v): return ('nan',)
    if mpmath.isinf(v): return ('inf', int(v < 0))
    return ('num', v)


TINY = mpf(2) ** -20000  # stands for a true value that underflows a long double


def true_value(name, n, a, b, fmt='d'):
    """('nan',) | ('inf', neg) | ('num', v) | ('mac',): answers that hang on
    signed zeros are checked against the Mac's"""
    f = name[:-1] if fmt in ('f', 'l') else name
    x = mpf(a)
    whole = lambda v: v == mpmath.floor(v)
    if fmt == 'l':  # the Mac's answers aren't used: no ('mac',), and the long double's ranges
        if f in ('cosh', 'sinh') and abs(a) > 12000: return ('inf', int(f == 'sinh' and a < 0))
        if f == 'erfc' and a > 110: return ('num', TINY)
        if f == 'tgamma':
            if a < 0 and whole(x): return ('nan',)
            if a > 1760: return ('inf', 0)
            # below -1755.455 musl's is 0, as a Mac's is, though near its poles Γ is
            # a number down to about -1765: accepted, with Γ's sign
            if a < -1755.455: return ('num', -TINY if int(mpmath.floor(x)) % 2 else TINY)
            return real(mpmath.gamma(x))
        if f in ('atan2', 'hypot', 'pow') and a == 0 or f in ('atan2', 'hypot') and b == 0:
            raise ValueError('a zero')  # not generated
        if f == 'pow':
            if a == 1 or b == 0: return ('num', mpf(1))
            neg = 0
            if a < 0:
                if not whole(mpf(b)): return ('nan',)
                neg = int(abs(b) < mpf(2) ** 64 and int(b) % 2 == 1)
            L = b * mpmath.log(abs(x), 2)
            if L > 16400: return ('inf', neg)
            if L < -16500: return ('num', -TINY if neg else TINY)
            v = mpmath.power(abs(x), mpf(b))
            return real(-v if neg else v)
    if f in ('acos', 'asin'): return real(getattr(mpmath, f)(x)) if abs(a) <= 1 else ('nan',)
    if f in ('atan', 'tan', 'expm1', 'asinh'): return real(getattr(mpmath, f)(x))
    if f == 'log1p':
        return ('nan',) if a < -1 else ('inf', 1) if a == -1 else real(mpmath.log1p(x))
    if f == 'sqrt': return ('nan',) if a < 0 else real(mpmath.sqrt(x))
    if f in ('log', 'log2', 'log10'):
        return ('nan',) if a < 0 else ('inf', 1) if a == 0 else real(mpmath.log(x, {'log': mpmath.e, 'log2': 2, 'log10': 10}[f]))
    if f in ('sin', 'cos', 'exp'): return real(getattr(mpmath, f)(x))
    if f == 'exp2': return real(mpmath.power(2, x))
    if f == 'cbrt': return real(mpmath.cbrt(abs(x)) * (-1 if a < 0 else 1))
    if f == 'acosh': return ('nan',) if a < 1 else real(mpmath.acosh(x))
    if f == 'atanh':
        return ('nan',) if abs(a) > 1 else ('inf', int(a < 0)) if abs(a) == 1 else real(mpmath.atanh(x))
    if f in ('cosh', 'sinh'):
        if abs(a) > (12000 if fmt == 'l' else 1000): return ('inf', int(f == 'sinh' and a < 0))
        return real(getattr(mpmath, f)(x))
    if f == 'tanh': return ('num', mpf(1 if a > 0 else -1)) if abs(a) > 60 else real(mpmath.tanh(x))
    if f == 'erf': return ('num', mpf(1 if a > 0 else -1)) if abs(a) > 12 else real(mpmath.erf(x))
    if f == 'erfc':
        if a > 30 and fmt != 'l': return ('num', mpf(0))  # under half the smallest subnormal
        if a < -12: return ('num', mpf(2))
        return real(mpmath.erfc(x))
    if f == 'lgamma':
        if a <= 0 and whole(x): return ('inf', 0)
        return real(mpmath.re(mpmath.loggamma(x)))
    if f == 'tgamma':
        if a == 0: return ('mac',)
        if a < 0 and whole(x): return ('nan',)
        if a > 172: return ('inf', 0)
        if a < -190: return ('mac',)  # a zero, whose sign is Γ's
        return real(mpmath.gamma(x))
    if f in ('j0', 'j1'): return real(mpmath.besselj(int(f[1]), x))
    if f in ('y0', 'y1'):
        return ('nan',) if a < 0 else ('inf', 1) if a == 0 else real(mpmath.bessely(int(f[1]), x))
    if f == 'jn': return real(mpmath.besselj(n, x))
    if f == 'yn': return ('nan',) if a < 0 else ('mac',) if a == 0 else real(mpmath.bessely(n, x))
    if f == '__exp10':
        if a > 310: return ('inf', 0)
        if a < -330: return ('num', mpf(0))
        return real(mpmath.power(10, x))
    if f == '__sinpi': return real(mpmath.sinpi(x))
    if f == '__cospi': return real(mpmath.cospi(x))
    if f == '__tanpi':
        s, c = mpmath.sinpi(x), mpmath.cospi(x)
        return ('mac',) if c == 0 else ('num', mpf(0)) if s == 0 else real(s / c)
    if f == 'atan2': return ('mac',) if a == 0 or b == 0 else real(mpmath.atan2(x, mpf(b)))
    if f == 'hypot': return real(mpmath.hypot(x, mpf(b)))
    if f == 'pow':
        if a == 0 or b == 0 or a == 1: return ('mac',)
        neg = 0
        if a < 0:
            if b != math.floor(b): return ('nan',)
            neg = int(abs(b) < 2 ** 53 and int(b) % 2 == 1)
        L = b * math.log2(abs(a))
        if L > (1100 if fmt == 'd' else 129): return ('inf', neg)
        if L < (-1200 if fmt == 'd' else -151): return ('mac',)  # a zero; its sign is pow's
        v = mpmath.power(abs(x), mpf(b))
        return real(-v if neg else v)
    raise ValueError(name)


def units(fmt, g, t):
    """How far the result g (from value()) is from the true value t, in units
    in the last place of t in fmt; None when one is a NaN or infinity and the
    other isn't."""
    p, emin, emax = FMT[fmt]
    if t[0] == 'nan' or g[0] == 'nan':
        return 0 if t[0] == 'nan' and g[0] == 'nan' else None
    if t[0] == 'inf':
        return 0 if g[0] == 'inf' and g[1] == t[1] else None
    v = t[1]
    top = (2 - mpf(2) ** -p) * mpf(2) ** emax  # from here up, v rounds to infinity
    unit_top = mpf(2) ** (emax - p + 1)
    if g[0] == 'inf' or abs(v) >= top:
        if g[0] == 'inf' and abs(v) >= top: return 0 if bool(g[1]) == (v < 0) else None
        # one overflowed and the other didn't: count infinity as the next
        # number past the largest
        gv = g[1] if g[0] == 'num' else (top + unit_top / 2) * (-1 if g[1] else 1)
        return float(abs(gv - v) / unit_top)
    g = g[1]
    if v == 0:
        e = emin
    else:
        e = max(int(mpmath.frexp(v)[1]) - 1, emin)
    return float(abs(g - v) / mpf(2) ** (e - p + 1))


def same_bits(fmt, x, y):
    if fmt == 'l':
        return x == y or value(fmt, x) == value(fmt, y) == ('nan',)
    return (math.isnan(x) and math.isnan(y)) or struct.pack('<d', x) == struct.pack('<d', y)


def judge(item):
    """(name, fmt, n, a, b, anuvad, mac) -> (Anuvad's units, the Mac's,
    whether it passes, why there's no true value)"""
    name, fmt, n, a, b, ga, gm = item
    mpmath.mp.prec = PREC
    same = same_bits(fmt, ga, gm)
    try:
        t = true_value(name, n, a, b, fmt)
    except (ValueError, ZeroDivisionError) as e:
        return None, None, same and fmt != 'l', f'no true value: {e}'
    if t == ('mac',):
        return 0 if same else None, 0, same, None
    va, vm = value(fmt, ga), value(fmt, gm)
    ua, um = units(fmt, va, t), units(fmt, vm, t)
    if fmt == 'l':  # against the true value alone, and a zero's sign is the true value's
        ok = ua is not None and ua <= LISTED_L.get(name, 1)
        if ok and va[0] == 'num' and va[1] == 0 and t[0] == 'num' and t[1] != 0 and va[2] != (t[1] < 0):
            ok = False
        return ua, um, ok, None
    if name in LISTED:
        ok = ua is not None and ua <= LISTED[name]
    else:
        ok = ua is not None and (ua <= 1 or (um is not None and ua <= um + 1))
    if ua is None and same:
        ok = True  # wrong the Mac's way: counted below
    if ok and ga == 0 and gm == 0 and math.copysign(1, ga) != math.copysign(1, gm):
        ok = False  # a zero's sign
    return ua, um, ok, None


# ---- running -----------------------------------------------------------------
def run(cmd, data):
    p = subprocess.run(cmd, input=data, capture_output=True)
    if p.returncode != 0 or len(p.stdout) * 4 != len(data):
        sys.exit(f"{' '.join(cmd[-3:])}: exit {p.returncode}, {len(p.stdout)} bytes\n{p.stderr.decode()[:500]}")
    return p.stdout


def main():
    inputs = []
    for name, num, fmt, kind in FUNCS:
        for _ in range(N):
            inputs.append((name, num, fmt) + (gen_l(kind) if fmt == 'l' else gen(fmt, kind)))
    # a record: the function's number, n, two doubles, and two long doubles (mathcalc3.c)
    rec = lambda num, fmt, n, a, b: struct.pack('<Bxxxidd', num, n, 0.0, 0.0) + bytes(8) + enc_l(a) + bytes(6) \
        + enc_l(b) + bytes(6) if fmt == 'l' else struct.pack('<Bxxxidd', num, n, a, b) + bytes(40)
    data = b''.join(rec(num, fmt, n, a, b) for name, num, fmt, n, a, b in inputs)
    mac = run([f'{A2}/mathcalc3-{ARCH}'], data)
    docker = ['docker', 'run', '--rm', '-i', '--tmpfs', '/tmp', '-v', f'{A1}:/run', '-v', f'{A2}:/a2']
    if os.environ.get('MAC_ONLY'):
        anu = mac
    elif ARCH == 'arm64':
        anu = run(docker + ['-e', f'ANUVAD_ROOT=/run/{ROOT}', 'kalpa-builder:11a17f0f9367', '/run/anuvad-dyld-arm64',
                            '/a2/mathcalc3-arm64'], data)
    else:  # under QEMU, whose x87 is exact: Docker's Rosetta isn't
        anu = run(docker + ['-e', f'ANUVAD_ROOT=/run/{ROOT}-x86_64', 'anuvad-qemu-user', 'sh', '-c',
                            'ulimit -s unlimited; exec qemu-x86_64 /run/anuvad-dyld-x86_64 /a2/mathcalc3-x86_64'], data)
    res = lambda out, k, fmt: out[16 * k:16 * k + 10] if fmt == 'l' else struct.unpack('<d', out[16 * k:16 * k + 8])[0]
    items = [(name, fmt, n, a, b, res(anu, k, fmt), res(mac, k, fmt))
             for k, (name, num, fmt, n, a, b) in enumerate(inputs)]
    with ProcessPoolExecutor(max_workers=int(os.environ.get('JOBS', 4))) as ex:
        verdicts = list(ex.map(judge, items, chunksize=200))
    print(f"== {ARCH}: {len(inputs)} inputs, {N} for each function; Anuvad ({ROOT}) and the Mac against "
          f"true values (mpmath, {PREC} bits), in units in the last place")
    failed = 0
    for i, (name, num, fmt, kind) in enumerate(FUNCS):
        part = list(zip(items[i * N:(i + 1) * N], verdicts[i * N:(i + 1) * N]))
        bad = [(it, v) for it, v in part if not v[2]]
        fin = lambda j: [v[j] for it, v in part if v[j] is not None]
        wa, wm = max(fin(0), default=0), max(fin(1), default=0)
        oa, om = sum(1 for x in fin(0) if x > 1), sum(1 for x in fin(1) if x > 1)
        differ = sum(1 for it, v in part if not same_bits(fmt, it[5], it[6]))
        nearer = sum(1 for it, v in part if v[0] is not None and v[1] is not None and v[0] < v[1])
        farther = sum(1 for it, v in part if v[0] is not None and v[1] is not None and v[0] > v[1])
        macway = sum(1 for it, v in part if v[0] is None and v[2])
        rule = f" (musl's: within {LISTED[name]:g})" if name in LISTED else \
            f" (within {LISTED_L.get(name, 1):g} of the true value)" if fmt == 'l' else ''
        print(f"{name:>9}: {N - len(bad)}/{N} pass{rule}; worst Anuvad {wa:.3g} units ({oa} over 1), "
              f"the Mac {wm:.3g} ({om} over 1); {differ} differ from the Mac: Anuvad nearer {nearer}, "
              f"the Mac nearer {farther}" + (f"; {macway} wrong as the Mac's" if macway else '')
              + (f"  ** {len(bad)} FAILED" if bad else ''))
        h = (lambda x: mpmath.nstr(x, 21)) if fmt == 'l' else (lambda x: x.hex())

        def line(it, v):
            arg = f"{it[2]}, {h(it[3])}" if name in ('jn', 'yn') else \
                f"{h(it[3])}, {h(it[4])}" if kind in ('two', 'pow') else h(it[3])
            return (f"      {name}({arg}): Anuvad {show(fmt, it[5])} ({v[0] if v[0] is None else f'{v[0]:.3g}'}), "
                    f"Mac {show(fmt, it[6])} ({v[1] if v[1] is None else f'{v[1]:.3g}'}){' ' + v[3] if v[3] else ''}")
        if bad:  # how the misses spread, and the worst
            over = [sum(1 for x in fin(0) if x > k) for k in (2, 16, 256)]
            print(f"      over 2 units: {over[0]}, over 16: {over[1]}, over 256: {over[2]}")
            worst = max(((it, v) for it, v in part if v[0] is not None), key=lambda iv: iv[1][0], default=None)
            if worst and worst[1][0] > 1:
                print(line(*worst) + '  (the worst)')
        for it, v in bad[:4]:
            print(line(it, v))
        failed += len(bad)
    print('all passed' if not failed else f'{failed} FAILED')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
