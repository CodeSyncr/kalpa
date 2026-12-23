/* Locales: setlocale and the xlocale calls, character classes (ctype and
 * wctype), and converting between multibyte text and wide characters.
 *
 * The names are the ones macOS has (src/locales.h), with the MB_CUR_MAX and
 * CODESET it reports for each. Two kinds of text: the C locale's, where each
 * byte is a character, and UTF-8; the few other multibyte encodings (SJIS,
 * EUC, Big5, GBK, GB18030) are read a byte at a time for now. Every locale
 * formats numbers, money and dates as C does: Kalpa has no macOS locale
 * data, so "de_DE.UTF-8" reads and writes UTF-8 but keeps the decimal point. */
/* The headers declare the ctype calls rather than defining them inline. */
#define _DONT_USE_CTYPE_INLINE_ 1
#include "internal.h"
#include <ctype.h>
#include <langinfo.h>
#include <limits.h>
#include <locale.h>
#include <nl_types.h>
#include <runetype.h>
#include <wchar.h>
#include <wctype.h>
#include <xlocale.h>

#include "locales.h"
#include "unicode.h"

#define NCAT 6 /* LC_COLLATE ... LC_MESSAGES, as categories 1-6 */
#define NAME_MAX_LEN 64
#define LOCALE_KEY 10 /* __PTK_LIBC_LOCALE_KEY */

struct _xlocale {
	char names[NCAT][NAME_MAX_LEN];
	int utf8; /* LC_CTYPE's encoding */
	char codeset[32];
	int on_heap;
	int mb; /* MB_CUR_MAX */
};

static struct _xlocale c_locale = {
	{"C", "C", "C", "C", "C", "C"}, 0, "US-ASCII", 0, 1,
};
static struct _xlocale global = {
	{"C", "C", "C", "C", "C", "C"}, 0, "US-ASCII", 0, 1,
};
static int global_lock;

/* Category numbers (1-6) for the LC_*_MASK bits, in mask order. */
static const int mask_cat[NCAT] = {LC_COLLATE, LC_CTYPE, LC_MESSAGES, LC_MONETARY, LC_NUMERIC, LC_TIME};
static const char *const cat_env[NCAT + 1] = {"LC_ALL", "LC_COLLATE", "LC_CTYPE", "LC_MONETARY",
					      "LC_NUMERIC", "LC_TIME", "LC_MESSAGES"};

static locale_t current(void)
{
	locale_t l = __anuvad_self()->tsd[LOCALE_KEY];
	return l ? l : &global;
}

/* NULL means the C locale and LC_GLOBAL_LOCALE the thread's, as on macOS. */
static locale_t norm(locale_t l)
{
	if (!l)
		return &c_locale;
	if (l == LC_GLOBAL_LOCALE)
		return current();
	return l;
}

/* ---- Names ---- */

static int by_name(const void *key, const void *m)
{
	return strcmp(key, ((const struct mac_locale *)m)->name);
}

static const struct mac_locale *find(const char *n)
{
	return bsearch(n, mac_locales, sizeof mac_locales / sizeof *mac_locales, sizeof *mac_locales, by_name);
}

/* Whether category cat (1-6) can be n: C and POSIX always, otherwise only
 * a name macOS has, spelled as it is there. A few ("UTF-8", la_LN's) have
 * only LC_CTYPE. */
static int valid_name(const char *n, int cat)
{
	if (!strcmp(n, "C") || !strcmp(n, "POSIX"))
		return 1;
	const struct mac_locale *m = find(n);
	return m && (m->all || cat == LC_CTYPE);
}

/* What "" stands for in category cat (1-6): LC_ALL, then LC_<cat>, then LANG. */
static const char *from_env(int cat)
{
	const char *v = getenv("LC_ALL");
	if (!v || !*v)
		v = getenv(cat_env[cat]);
	if (!v || !*v)
		v = getenv("LANG");
	return v && *v ? v : "C";
}

static void set_ctype(struct _xlocale *l)
{
	const char *n = l->names[LC_CTYPE - 1];
	const struct mac_locale *m = strcmp(n, "C") && strcmp(n, "POSIX") ? find(n) : 0;
	if (!m) {
		l->utf8 = 0;
		l->mb = 1;
		strcpy(l->codeset, "US-ASCII");
		return;
	}
	/* No codeset in the name (fr_FR) is UTF-8 with an empty CODESET, as on macOS. */
	l->mb = m->mb;
	l->utf8 = m->mb == 4 && (!*m->codeset || !strncmp(m->codeset, "UTF-8", 5));
	strcpy(l->codeset, m->codeset);
}

/* Sets the categories in mask (LC_*_MASK bits) of l to name; 0, or -1 if a name isn't a locale. */
static int apply(struct _xlocale *l, int mask, const char *name)
{
	char want[NCAT][NAME_MAX_LEN];
	for (int i = 0; i < NCAT; i++) {
		if (!(mask & (1 << i)))
			continue;
		int cat = mask_cat[i];
		const char *n = *name ? name : from_env(cat);
		if (!valid_name(n, cat))
			return -1;
		strcpy(want[cat - 1], n);
	}
	for (int i = 0; i < NCAT; i++)
		if (mask & (1 << i))
			strcpy(l->names[mask_cat[i] - 1], want[mask_cat[i] - 1]);
	set_ctype(l);
	return 0;
}

/* ---- setlocale and the POSIX 2008 calls ---- */

static char all_name[NCAT * NAME_MAX_LEN + NCAT];

static const char *name_of_all(const struct _xlocale *l)
{
	int same = 1;
	for (int i = 1; i < NCAT; i++)
		same &= !strcmp(l->names[i], l->names[0]);
	if (same)
		return l->names[0];
	all_name[0] = 0;
	for (int i = 0; i < NCAT; i++) {
		if (i)
			strcat(all_name, "/");
		strcat(all_name, l->names[i]);
	}
	return all_name;
}

API char *setlocale(int cat, const char *name)
{
	if (cat < LC_ALL || cat > LC_MESSAGES) {
		errno = EINVAL;
		return 0;
	}
	__anuvad_lock(&global_lock);
	char *r = 0;
	if (!name) {
		r = (char *)(cat == LC_ALL ? name_of_all(&global) : global.names[cat - 1]);
	} else if (cat == LC_ALL && strchr(name, '/')) {
		/* What setlocale(LC_ALL, NULL) gave back when the categories differed. */
		struct _xlocale l = global;
		const char *p = name;
		int ok = 1;
		for (int i = 0; i < NCAT && ok; i++) {
			size_t k = strcspn(p, "/");
			char one[NAME_MAX_LEN];
			if (k >= sizeof one || (i < NCAT - 1 && p[k] != '/')) {
				ok = 0;
				break;
			}
			memcpy(one, p, k);
			one[k] = 0;
			ok = valid_name(one, i + 1);
			if (ok)
				strcpy(l.names[i], one);
			p += k + (p[k] == '/');
		}
		if (ok) {
			set_ctype(&l);
			global = l;
			r = (char *)name_of_all(&global);
		}
	} else {
		struct _xlocale l = global;
		int mask = cat == LC_ALL ? LC_ALL_MASK : 0;
		for (int i = 0; i < NCAT; i++)
			if (mask_cat[i] == cat)
				mask = 1 << i;
		if (!apply(&l, mask, name)) {
			global = l;
			r = (char *)(cat == LC_ALL ? name_of_all(&global) : global.names[cat - 1]);
		}
	}
	__mb_cur_max = global.mb;
	__anuvad_unlock(&global_lock);
	return r;
}

API locale_t newlocale(int mask, const char *name, locale_t base)
{
	if (mask & ~LC_ALL_MASK || !name) {
		errno = EINVAL;
		return 0;
	}
	struct _xlocale *l = malloc(sizeof *l);
	if (!l)
		return 0;
	*l = *norm(base);
	l->on_heap = 1;
	if (apply(l, mask, name)) {
		free(l);
		errno = ENOENT;
		return 0;
	}
	if (base && base != LC_GLOBAL_LOCALE && base->on_heap)
		free(base);
	return l;
}

API locale_t duplocale(locale_t base)
{
	struct _xlocale *l = malloc(sizeof *l);
	if (!l)
		return 0;
	*l = *norm(base);
	l->on_heap = 1;
	return l;
}

API int freelocale(locale_t l)
{
	if (!l || l == LC_GLOBAL_LOCALE || !l->on_heap) {
		errno = EINVAL;
		return -1;
	}
	free(l);
	return 0;
}

API locale_t uselocale(locale_t l)
{
	struct anuvad_thread *t = __anuvad_self();
	locale_t old = t->tsd[LOCALE_KEY] ? (locale_t)t->tsd[LOCALE_KEY] : LC_GLOBAL_LOCALE;
	if (l)
		t->tsd[LOCALE_KEY] = l == LC_GLOBAL_LOCALE ? 0 : l;
	return old;
}

API const char *querylocale(int mask, locale_t l)
{
	l = norm(l);
	for (int i = 0; i < NCAT; i++)
		if (mask & (1 << i))
			return l->names[mask_cat[i] - 1];
	errno = EINVAL;
	return 0;
}

/* MB_CUR_MAX: older programs read the variable, newer ones call. */
API int __mb_cur_max = 1;
API int ___mb_cur_max(void) { return current()->mb; }
API int ___mb_cur_max_l(locale_t l) { return norm(l)->mb; }

/* ---- lconv and nl_langinfo: C's in every locale ---- */

static struct lconv c_lconv = {
	".", "", "", "", "", "", "", "", "", "",
	CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX,
	CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX,
};

API struct lconv *localeconv(void) { return &c_lconv; }
API struct lconv *localeconv_l(locale_t l) { return &c_lconv; }

static const char *const langinfo[] = {
	[D_T_FMT] = "%a %b %e %H:%M:%S %Y", [D_FMT] = "%m/%d/%y", [T_FMT] = "%H:%M:%S",
	[T_FMT_AMPM] = "%I:%M:%S %p", [AM_STR] = "AM", [PM_STR] = "PM",
	[DAY_1] = "Sunday", [DAY_2] = "Monday", [DAY_3] = "Tuesday", [DAY_4] = "Wednesday",
	[DAY_5] = "Thursday", [DAY_6] = "Friday", [DAY_7] = "Saturday",
	[ABDAY_1] = "Sun", [ABDAY_2] = "Mon", [ABDAY_3] = "Tue", [ABDAY_4] = "Wed",
	[ABDAY_5] = "Thu", [ABDAY_6] = "Fri", [ABDAY_7] = "Sat",
	[MON_1] = "January", [MON_2] = "February", [MON_3] = "March", [MON_4] = "April",
	[MON_5] = "May", [MON_6] = "June", [MON_7] = "July", [MON_8] = "August",
	[MON_9] = "September", [MON_10] = "October", [MON_11] = "November", [MON_12] = "December",
	[ABMON_1] = "Jan", [ABMON_2] = "Feb", [ABMON_3] = "Mar", [ABMON_4] = "Apr",
	[ABMON_5] = "May", [ABMON_6] = "Jun", [ABMON_7] = "Jul", [ABMON_8] = "Aug",
	[ABMON_9] = "Sep", [ABMON_10] = "Oct", [ABMON_11] = "Nov", [ABMON_12] = "Dec",
	[ERA] = "", [ERA_D_FMT] = "", [ERA_D_T_FMT] = "", [ERA_T_FMT] = "", [ALT_DIGITS] = "",
	[RADIXCHAR] = ".", [THOUSEP] = "", [YESEXPR] = "^[yY]", [NOEXPR] = "^[nN]",
	[YESSTR] = "yes", [NOSTR] = "no", [CRNCYSTR] = "", [D_MD_ORDER] = "md",
};

API char *nl_langinfo_l(nl_item item, locale_t l)
{
	if (item == CODESET)
		return norm(l)->codeset;
	if (item > 0 && item < (nl_item)(sizeof langinfo / sizeof *langinfo) && langinfo[item])
		return (char *)langinfo[item];
	return "";
}

API char *nl_langinfo(nl_item item) { return nl_langinfo_l(item, LC_GLOBAL_LOCALE); }

/* ---- Message catalogs: none, so every lookup gives the default ---- */

API nl_catd catopen(const char *name, int flag)
{
	errno = ENOENT;
	return (nl_catd)-1;
}
API char *catgets(nl_catd cat, int set, int num, const char *dflt) { return (char *)dflt; }
API int catclose(nl_catd cat)
{
	if (cat == (nl_catd)-1) {
		errno = EBADF;
		return -1;
	}
	return 0;
}

/* ---- Character classes ---- */

#define ASCII_A(v) (_CTYPE_A | _CTYPE_G | _CTYPE_R | (v))
#define ASCII_P (_CTYPE_P | _CTYPE_G | _CTYPE_R)
#define ASCII_D(v) (_CTYPE_D | _CTYPE_G | _CTYPE_R | _CTYPE_X | (v))
#define CTL _CTYPE_C
#define SPC (_CTYPE_C | _CTYPE_S)

/* The C locale's table, as a Mac's _DefaultRuneLocale has it; the
 * low byte of a digit or letter is its value as a digit. Mac programs'
 * inline isalpha() and friends read it directly for ASCII. */
API _RuneLocale _DefaultRuneLocale = {
	.__magic = {'R', 'u', 'n', 'e', 'M', 'a', 'g', 'A'},
	.__encoding = "NONE",
	.__invalid_rune = 0xFFFD,
	.__runetype = {
		CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, SPC | _CTYPE_B, SPC, SPC, SPC, SPC, CTL, CTL,
		CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL, CTL,
		_CTYPE_S | _CTYPE_B | _CTYPE_R, ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P,
		ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P,
		ASCII_D(0), ASCII_D(1), ASCII_D(2), ASCII_D(3), ASCII_D(4), ASCII_D(5), ASCII_D(6), ASCII_D(7),
		ASCII_D(8), ASCII_D(9), ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P,
		ASCII_P, ASCII_A(_CTYPE_U | _CTYPE_X | 10), ASCII_A(_CTYPE_U | _CTYPE_X | 11),
		ASCII_A(_CTYPE_U | _CTYPE_X | 12), ASCII_A(_CTYPE_U | _CTYPE_X | 13), ASCII_A(_CTYPE_U | _CTYPE_X | 14),
		ASCII_A(_CTYPE_U | _CTYPE_X | 15), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U),
		ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U),
		ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U),
		ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U),
		ASCII_A(_CTYPE_U), ASCII_A(_CTYPE_U), ASCII_P, ASCII_P, ASCII_P, ASCII_P, ASCII_P,
		ASCII_P, ASCII_A(_CTYPE_L | _CTYPE_X | 10), ASCII_A(_CTYPE_L | _CTYPE_X | 11),
		ASCII_A(_CTYPE_L | _CTYPE_X | 12), ASCII_A(_CTYPE_L | _CTYPE_X | 13), ASCII_A(_CTYPE_L | _CTYPE_X | 14),
		ASCII_A(_CTYPE_L | _CTYPE_X | 15), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L),
		ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L),
		ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L),
		ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L),
		ASCII_A(_CTYPE_L), ASCII_A(_CTYPE_L), ASCII_P, ASCII_P, ASCII_P, ASCII_P, CTL,
	},
};

API _RuneLocale *_CurrentRuneLocale = &_DefaultRuneLocale;

__attribute__((constructor)) static void fill_maps(void)
{
	for (int c = 0; c < 256; c++) {
		_DefaultRuneLocale.__maplower[c] = c >= 'A' && c <= 'Z' ? c + 32 : c;
		_DefaultRuneLocale.__mapupper[c] = c >= 'a' && c <= 'z' ? c - 32 : c;
	}
}

static uint32_t uni_bits(uint32_t c)
{
	size_t lo = 0, hi = sizeof uni_ranges / sizeof *uni_ranges;
	while (lo < hi) {
		size_t mid = (lo + hi) / 2;
		if (c < uni_ranges[mid].lo)
			hi = mid;
		else if (c > uni_ranges[mid].hi)
			lo = mid + 1;
		else
			return uni_ranges[mid].bits;
	}
	return 0;
}

static uint32_t uni_map(const struct uni_map *m, size_t n, uint32_t c)
{
	size_t lo = 0, hi = n;
	while (lo < hi) {
		size_t mid = (lo + hi) / 2;
		if (c < m[mid].from)
			hi = mid;
		else if (c > m[mid].from)
			lo = mid + 1;
		else
			return m[mid].to;
	}
	return c;
}

static unsigned long runetype(int c, locale_t l)
{
	if (c < 0)
		return 0;
	if (c < 128)
		return _DefaultRuneLocale.__runetype[c];
	return norm(l)->utf8 ? uni_bits((uint32_t)c) : 0;
}

static int toupper_in(int c, locale_t l)
{
	if (c < 0)
		return c;
	if (c < 128)
		return c >= 'a' && c <= 'z' ? c - 32 : c;
	return norm(l)->utf8 ? (int)uni_map(uni_upper, sizeof uni_upper / sizeof *uni_upper, (uint32_t)c) : c;
}

static int tolower_in(int c, locale_t l)
{
	if (c < 0)
		return c;
	if (c < 128)
		return c >= 'A' && c <= 'Z' ? c + 32 : c;
	return norm(l)->utf8 ? (int)uni_map(uni_lower, sizeof uni_lower / sizeof *uni_lower, (uint32_t)c) : c;
}

/* What <ctype.h>'s inline functions call, named as macOS exports them:
 * some with two underscores, some with three. */
API int __maskrune(int c, unsigned long f) { return (int)(runetype(c, LC_GLOBAL_LOCALE) & f); }
API int __maskrune_l(int c, unsigned long f, locale_t l) { return (int)(runetype(c, l) & f); }
API int __istype(int c, unsigned long f) { return !!(runetype(c, LC_GLOBAL_LOCALE) & f); }
API int __istype_l(int c, unsigned long f, locale_t l) { return !!(runetype(c, l) & f); }
API int __isctype(int c, unsigned long f) { return c < 0 || c >= 256 ? 0 : !!(_DefaultRuneLocale.__runetype[c] & f); }
API unsigned long ___runetype(int c) { return runetype(c, LC_GLOBAL_LOCALE); }
API unsigned long ___runetype_l(int c, locale_t l) { return runetype(c, l); }
API int ___toupper(int c) { return toupper_in(c, LC_GLOBAL_LOCALE); }
API int ___tolower(int c) { return tolower_in(c, LC_GLOBAL_LOCALE); }
API int ___toupper_l(int c, locale_t l) { return toupper_in(c, l); }
API int ___tolower_l(int c, locale_t l) { return tolower_in(c, l); }
API int __toupper(int c) { return toupper_in(c, LC_GLOBAL_LOCALE); }
API int __tolower(int c) { return tolower_in(c, LC_GLOBAL_LOCALE); }
API int __toupper_l(int c, locale_t l) { return toupper_in(c, l); }
API int __tolower_l(int c, locale_t l) { return tolower_in(c, l); }

/* The function forms of what <ctype.h> and <wctype.h> also have inline. */
#undef isalpha
#undef isupper
#undef islower
#undef isdigit
#undef isxdigit
#undef isspace
#undef ispunct
#undef isalnum
#undef isprint
#undef isgraph
#undef iscntrl
#undef isblank
#undef iswalpha
#undef iswupper
#undef iswlower
#undef iswdigit
#undef iswxdigit
#undef iswspace
#undef iswpunct
#undef iswalnum
#undef iswprint
#undef iswgraph
#undef iswcntrl
#undef iswblank
#undef toupper
#undef tolower
#undef towupper
#undef towlower
#undef digittoint
#undef isascii
#undef toascii

static int has(int c, locale_t l, unsigned long bits) { return (runetype(c, l) & bits) != 0; }

#define CLASS(name, bits)                                                                         \
	API int is##name(int c) { return has(c, LC_GLOBAL_LOCALE, bits); }                        \
	API int is##name##_l(int c, locale_t l) { return has(c, l, bits); }                       \
	API int isw##name(wint_t c) { return has((int)c, LC_GLOBAL_LOCALE, bits); }               \
	API int isw##name##_l(wint_t c, locale_t l) { return has((int)c, l, bits); }

CLASS(alpha, _CTYPE_A)
CLASS(upper, _CTYPE_U)
CLASS(lower, _CTYPE_L)
CLASS(digit, _CTYPE_D)
CLASS(xdigit, _CTYPE_X)
CLASS(space, _CTYPE_S)
CLASS(punct, _CTYPE_P)
CLASS(alnum, _CTYPE_A | _CTYPE_D)
CLASS(print, _CTYPE_R)
CLASS(graph, _CTYPE_G)
CLASS(cntrl, _CTYPE_C)
CLASS(blank, _CTYPE_B)

API int isascii(int c) { return (c & ~0x7F) == 0; }
API int toascii(int c) { return c & 0x7F; }
API int digittoint(int c) { return (int)(runetype(c, LC_GLOBAL_LOCALE) & 0xFF); }
API int digittoint_l(int c, locale_t l) { return (int)(runetype(c, l) & 0xFF); }
API int toupper(int c) { return toupper_in(c, LC_GLOBAL_LOCALE); }
API int tolower(int c) { return tolower_in(c, LC_GLOBAL_LOCALE); }
API int toupper_l(int c, locale_t l) { return toupper_in(c, l); }
API int tolower_l(int c, locale_t l) { return tolower_in(c, l); }
API wint_t towupper(wint_t c) { return (wint_t)toupper_in((int)c, LC_GLOBAL_LOCALE); }
API wint_t towlower(wint_t c) { return (wint_t)tolower_in((int)c, LC_GLOBAL_LOCALE); }
API wint_t towupper_l(wint_t c, locale_t l) { return (wint_t)toupper_in((int)c, l); }
API wint_t towlower_l(wint_t c, locale_t l) { return (wint_t)tolower_in((int)c, l); }

static const struct {
	const char *name;
	unsigned long bits;
} classes[] = {
	{"alnum", _CTYPE_A | _CTYPE_D}, {"alpha", _CTYPE_A}, {"blank", _CTYPE_B}, {"cntrl", _CTYPE_C},
	{"digit", _CTYPE_D}, {"graph", _CTYPE_G}, {"lower", _CTYPE_L}, {"print", _CTYPE_R},
	{"punct", _CTYPE_P}, {"space", _CTYPE_S}, {"upper", _CTYPE_U}, {"xdigit", _CTYPE_X},
	{"ideogram", _CTYPE_I}, {"special", _CTYPE_T}, {"phonogram", _CTYPE_Q}, {"rune", 0xFFFFFF00L},
};

API wctype_t wctype_l(const char *name, locale_t l)
{
	for (size_t i = 0; i < sizeof classes / sizeof *classes; i++)
		if (!strcmp(name, classes[i].name))
			return classes[i].bits;
	return 0;
}
API wctype_t wctype(const char *name) { return wctype_l(name, LC_GLOBAL_LOCALE); }
API int iswctype_l(wint_t c, wctype_t t, locale_t l) { return (runetype((int)c, l) & t) != 0; }
API int iswctype(wint_t c, wctype_t t) { return iswctype_l(c, t, LC_GLOBAL_LOCALE); }

API wctrans_t wctrans_l(const char *name, locale_t l)
{
	if (!strcmp(name, "tolower"))
		return (wctrans_t)1;
	if (!strcmp(name, "toupper"))
		return (wctrans_t)2;
	errno = EINVAL;
	return 0;
}
API wctrans_t wctrans(const char *name) { return wctrans_l(name, LC_GLOBAL_LOCALE); }
API wint_t towctrans_l(wint_t c, wctrans_t t, locale_t l)
{
	if (t == (wctrans_t)1)
		return (wint_t)tolower_in((int)c, l);
	if (t == (wctrans_t)2)
		return (wint_t)toupper_in((int)c, l);
	errno = EINVAL;
	return c;
}
API wint_t towctrans(wint_t c, wctrans_t t) { return towctrans_l(c, t, LC_GLOBAL_LOCALE); }

static int width(wchar_t c, locale_t l)
{
	if (c == 0)
		return 0;
	unsigned long t = runetype((int)c, l);
	if (t & _CTYPE_SWM)
		return (int)((t & _CTYPE_SWM) >> _CTYPE_SWS);
	return (t & _CTYPE_R) ? 1 : -1;
}

API int __wcwidth(int c) { return width((wchar_t)c, LC_GLOBAL_LOCALE); }
API int __wcwidth_l(int c, locale_t l) { return width((wchar_t)c, l); }
API int wcwidth(wchar_t c) { return width(c, LC_GLOBAL_LOCALE); }
API int wcwidth_l(wchar_t c, locale_t l) { return width(c, l); }
API int wcswidth_l(const wchar_t *s, size_t n, locale_t l)
{
	int total = 0;
	for (; n && *s; s++, n--) {
		int w = width(*s, l);
		if (w < 0)
			return -1;
		total += w;
	}
	return total;
}
API int wcswidth(const wchar_t *s, size_t n) { return wcswidth_l(s, n, LC_GLOBAL_LOCALE); }

/* ---- Multibyte text and wide characters ---- */

/* What a mbstate_t holds between calls: the bytes of a UTF-8 sequence still
 * to come, and its value so far. */
struct mbst {
	uint32_t want;
	uint32_t value;
	uint32_t min;
};
_Static_assert(sizeof(struct mbst) <= sizeof(mbstate_t), "mbstate_t");

static mbstate_t internal_states[8];

API size_t mbrtowc_l(wchar_t *pwc, const char *s, size_t n, mbstate_t *ps, locale_t l)
{
	struct mbst *st = (struct mbst *)(ps ? ps : &internal_states[0]);
	if (!s) {
		pwc = 0;
		s = "";
		n = 1;
	}
	if (n == 0)
		return (size_t)-2;
	if (!norm(l)->utf8) {
		unsigned char c = (unsigned char)*s;
		if (pwc)
			*pwc = c;
		return c != 0;
	}
	const unsigned char *p = (const unsigned char *)s;
	size_t used = 0;
	uint32_t v = st->value, want = st->want, min = st->min;
	if (!want) {
		unsigned char c = p[used++];
		if (c < 0x80) {
			if (pwc)
				*pwc = c;
			return c != 0;
		}
		if (c >= 0xC2 && c <= 0xDF)
			want = 1, v = c & 0x1F, min = 0x80;
		else if (c >= 0xE0 && c <= 0xEF)
			want = 2, v = c & 0x0F, min = 0x800;
		else if (c >= 0xF0 && c <= 0xF4)
			want = 3, v = c & 0x07, min = 0x10000;
		else
			goto bad;
	}
	while (want) {
		if (used == n) {
			st->want = want;
			st->value = v;
			st->min = min;
			return (size_t)-2;
		}
		unsigned char c = p[used++];
		if ((c & 0xC0) != 0x80)
			goto bad;
		v = v << 6 | (c & 0x3F);
		want--;
	}
	memset(st, 0, sizeof *st);
	if (v < min || v > 0x10FFFF || (v >= 0xD800 && v <= 0xDFFF))
		goto bad;
	if (pwc)
		*pwc = (wchar_t)v;
	return v ? used : 0;
bad:
	memset(st, 0, sizeof *st);
	errno = EILSEQ;
	return (size_t)-1;
}

API size_t wcrtomb_l(char *s, wchar_t wc, mbstate_t *ps, locale_t l)
{
	char buf[MB_LEN_MAX];
	if (!s) {
		s = buf;
		wc = 0;
	}
	if (ps)
		memset(ps, 0, sizeof(struct mbst));
	uint32_t c = (uint32_t)wc;
	if (!norm(l)->utf8) {
		if (c > 0xFF) {
			errno = EILSEQ;
			return (size_t)-1;
		}
		*s = (char)c;
		return 1;
	}
	if (c < 0x80) {
		s[0] = (char)c;
		return 1;
	}
	if (c < 0x800) {
		s[0] = (char)(0xC0 | c >> 6);
		s[1] = (char)(0x80 | (c & 0x3F));
		return 2;
	}
	if (c >= 0xD800 && c <= 0xDFFF)
		goto bad;
	if (c < 0x10000) {
		s[0] = (char)(0xE0 | c >> 12);
		s[1] = (char)(0x80 | (c >> 6 & 0x3F));
		s[2] = (char)(0x80 | (c & 0x3F));
		return 3;
	}
	if (c < 0x110000) {
		s[0] = (char)(0xF0 | c >> 18);
		s[1] = (char)(0x80 | (c >> 12 & 0x3F));
		s[2] = (char)(0x80 | (c >> 6 & 0x3F));
		s[3] = (char)(0x80 | (c & 0x3F));
		return 4;
	}
bad:
	errno = EILSEQ;
	return (size_t)-1;
}

API size_t mbrtowc(wchar_t *pwc, const char *s, size_t n, mbstate_t *ps)
{
	return mbrtowc_l(pwc, s, n, ps ? ps : &internal_states[1], LC_GLOBAL_LOCALE);
}
API size_t wcrtomb(char *s, wchar_t wc, mbstate_t *ps) { return wcrtomb_l(s, wc, ps, LC_GLOBAL_LOCALE); }
API size_t mbrlen_l(const char *s, size_t n, mbstate_t *ps, locale_t l)
{
	return mbrtowc_l(0, s, n, ps ? ps : &internal_states[2], l);
}
API size_t mbrlen(const char *s, size_t n, mbstate_t *ps) { return mbrlen_l(s, n, ps, LC_GLOBAL_LOCALE); }

API int mbsinit_l(const mbstate_t *ps, locale_t l) { return !ps || !((const struct mbst *)ps)->want; }
API int mbsinit(const mbstate_t *ps) { return mbsinit_l(ps, LC_GLOBAL_LOCALE); }

API int mbtowc_l(wchar_t *pwc, const char *s, size_t n, locale_t l)
{
	mbstate_t *st = &internal_states[3];
	if (!s) {
		memset(st, 0, sizeof *st);
		return 0; /* neither encoding has shift states */
	}
	size_t r = mbrtowc_l(pwc, s, n, st, l);
	if (r == (size_t)-2) {
		memset(st, 0, sizeof *st);
		errno = EILSEQ;
		return -1;
	}
	return (int)r;
}
API int mbtowc(wchar_t *pwc, const char *s, size_t n) { return mbtowc_l(pwc, s, n, LC_GLOBAL_LOCALE); }
API int mblen_l(const char *s, size_t n, locale_t l) { return mbtowc_l(0, s, n, l); }
API int mblen(const char *s, size_t n) { return mbtowc_l(0, s, n, LC_GLOBAL_LOCALE); }

API int wctomb_l(char *s, wchar_t wc, locale_t l)
{
	if (!s)
		return 0;
	return (int)wcrtomb_l(s, wc, 0, l);
}
API int wctomb(char *s, wchar_t wc) { return wctomb_l(s, wc, LC_GLOBAL_LOCALE); }

API wint_t btowc_l(int c, locale_t l)
{
	if (c == EOF)
		return WEOF;
	if (!norm(l)->utf8)
		return (wint_t)(unsigned char)c;
	return (c & 0x80) ? WEOF : (wint_t)c;
}
API wint_t btowc(int c) { return btowc_l(c, LC_GLOBAL_LOCALE); }

API int wctob_l(wint_t c, locale_t l)
{
	if (!norm(l)->utf8)
		return c <= 0xFF ? (int)c : EOF;
	return c < 0x80 ? (int)c : EOF;
}
API int wctob(wint_t c) { return wctob_l(c, LC_GLOBAL_LOCALE); }

/* Converts at most nms bytes of *src, writing at most len wide characters. */
API size_t mbsnrtowcs_l(wchar_t *dst, const char **src, size_t nms, size_t len, mbstate_t *ps, locale_t l)
{
	if (!ps)
		ps = &internal_states[4];
	const char *s = *src;
	size_t count = 0;
	wchar_t w;
	while (!dst || count < len) {
		size_t r = mbrtowc_l(&w, s, nms, ps, l);
		if (r == (size_t)-1) {
			if (dst)
				*src = s;
			return (size_t)-1;
		}
		if (r == (size_t)-2) {
			/* The bytes allowed end inside a character; it's kept in *ps. */
			s += nms;
			break;
		}
		if (r == 0) {
			if (dst) {
				*dst = 0;
				*src = 0;
			}
			return count;
		}
		if (dst)
			dst[count] = w;
		count++;
		s += r;
		nms -= r;
	}
	if (dst)
		*src = s;
	return count;
}

API size_t mbsrtowcs_l(wchar_t *dst, const char **src, size_t len, mbstate_t *ps, locale_t l)
{
	return mbsnrtowcs_l(dst, src, SIZE_MAX, len, ps, l);
}
API size_t mbsnrtowcs(wchar_t *dst, const char **src, size_t nms, size_t len, mbstate_t *ps)
{
	return mbsnrtowcs_l(dst, src, nms, len, ps, LC_GLOBAL_LOCALE);
}
API size_t mbsrtowcs(wchar_t *dst, const char **src, size_t len, mbstate_t *ps)
{
	return mbsnrtowcs_l(dst, src, SIZE_MAX, len, ps, LC_GLOBAL_LOCALE);
}
API size_t mbstowcs_l(wchar_t *dst, const char *src, size_t len, locale_t l)
{
	mbstate_t st;
	memset(&st, 0, sizeof st);
	return mbsnrtowcs_l(dst, &src, SIZE_MAX, len, &st, l);
}
API size_t mbstowcs(wchar_t *dst, const char *src, size_t len) { return mbstowcs_l(dst, src, len, LC_GLOBAL_LOCALE); }

/* Converts at most nwc wide characters of *src, writing at most len bytes. */
API size_t wcsnrtombs_l(char *dst, const wchar_t **src, size_t nwc, size_t len, mbstate_t *ps, locale_t l)
{
	const wchar_t *s = *src;
	size_t count = 0;
	char buf[MB_LEN_MAX];
	for (; nwc; nwc--, s++) {
		size_t r = wcrtomb_l(buf, *s, ps, l);
		if (r == (size_t)-1) {
			if (dst)
				*src = s;
			return (size_t)-1;
		}
		if (dst) {
			if (count + r > len)
				break;
			memcpy(dst + count, buf, r);
		}
		if (*s == 0) {
			if (dst)
				*src = 0;
			return count;
		}
		count += r;
	}
	if (dst)
		*src = s;
	return count;
}

API size_t wcsrtombs_l(char *dst, const wchar_t **src, size_t len, mbstate_t *ps, locale_t l)
{
	return wcsnrtombs_l(dst, src, SIZE_MAX, len, ps, l);
}
API size_t wcsnrtombs(char *dst, const wchar_t **src, size_t nwc, size_t len, mbstate_t *ps)
{
	return wcsnrtombs_l(dst, src, nwc, len, ps, LC_GLOBAL_LOCALE);
}
API size_t wcsrtombs(char *dst, const wchar_t **src, size_t len, mbstate_t *ps)
{
	return wcsnrtombs_l(dst, src, SIZE_MAX, len, ps, LC_GLOBAL_LOCALE);
}
API size_t wcstombs_l(char *dst, const wchar_t *src, size_t len, locale_t l)
{
	return wcsnrtombs_l(dst, &src, SIZE_MAX, len, 0, l);
}
API size_t wcstombs(char *dst, const wchar_t *src, size_t len) { return wcstombs_l(dst, src, len, LC_GLOBAL_LOCALE); }

/* ---- Collation: C's (byte or code-point order) in every locale ---- */

API int strcoll_l(const char *a, const char *b, locale_t l) { return strcmp(a, b); }
API int strcoll(const char *a, const char *b) { return strcmp(a, b); }

API size_t strxfrm_l(char *dst, const char *src, size_t n, locale_t l)
{
	size_t len = strlen(src);
	if (n) {
		size_t k = len < n ? len : n - 1;
		memcpy(dst, src, k);
		dst[k] = 0;
	}
	return len;
}
API size_t strxfrm(char *dst, const char *src, size_t n) { return strxfrm_l(dst, src, n, LC_GLOBAL_LOCALE); }

API int wcscoll_l(const wchar_t *a, const wchar_t *b, locale_t l) { return wcscmp(a, b); }
API int wcscoll(const wchar_t *a, const wchar_t *b) { return wcscmp(a, b); }

API size_t wcsxfrm_l(wchar_t *dst, const wchar_t *src, size_t n, locale_t l)
{
	size_t len = wcslen(src);
	if (n) {
		size_t k = len < n ? len : n - 1;
		memcpy(dst, src, k * sizeof *src);
		dst[k] = 0;
	}
	return len;
}
API size_t wcsxfrm(wchar_t *dst, const wchar_t *src, size_t n) { return wcsxfrm_l(dst, src, n, LC_GLOBAL_LOCALE); }
