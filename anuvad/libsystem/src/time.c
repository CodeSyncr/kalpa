/* Calendar time: gmtime, localtime, mktime, strftime and the rest.
 *
 * Mac programs see this code's quirks, so it follows macOS's own (tzcode,
 * in Apple's open-source Libc, stdtime/FreeBSD/localtime.c) step by step:
 * - A zone is one list of up to 1200 changes: a zone file's, then the
 *   changes its closing POSIX rule makes for the years after; or, for a
 *   POSIX rule in TZ, the rule's changes from 1970 on. A list that repeats
 *   every 400 years repeats outside itself too; after any other, its last
 *   kind of time goes on.
 * - tzname follows the last conversion, as tzcode's localsub sets it.
 * - mktime is a binary search over time_t, with tzcode's fallbacks.
 * - Zone state is reused between zones, stale parts and all.
 *
 * TZ unset means /etc/localtime; a name is a file under the zoneinfo
 * directory, /usr/share/zoneinfo on Linux as on macOS. A TZ rule with no
 * dates takes them from posixrules there, as macOS does. */
#include "internal.h"
#include <limits.h>
#include <sys/stat.h>
#include <time.h>
#include <xlocale.h>

int pthread_key_init_np(int key, void (*destructor)(void *));

#define TZDIR "/usr/share/zoneinfo"
#define TZDEFAULT "/etc/localtime"
#define TZDEFRULES "posixrules"
#define TZDEFRULESTRING ",M4.1.0,M10.5.0"
#define TZ_MAX_TIMES 1200
#define TZ_MAX_TYPES 256
#define TZ_MAX_CHARS 50
#define TZ_MAX_LEAPS 50
#define TZ_ABBR_MAX_LEN 255
#define TZ_ABBR_CHAR_SET "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 :+-._"
#define GRANDPARENTED "Local time zone must be set--see zic manual page"
#define NAME_MAX_ 1024 /* FILENAME_MAX on macOS */

#define SECSPERMIN 60
#define MINSPERHOUR 60
#define HOURSPERDAY 24
#define DAYSPERWEEK 7
#define DAYSPERNYEAR 365
#define DAYSPERLYEAR 366
#define SECSPERHOUR (SECSPERMIN * MINSPERHOUR)
#define SECSPERDAY ((long)SECSPERHOUR * HOURSPERDAY)
#define MONSPERYEAR 12
#define EPOCH_YEAR 1970
#define EPOCH_WDAY 4
#define TM_YEAR_BASE 1900
#define YEARSPERREPEAT 400
#define AVGSECSPERYEAR 31556952L
#define SECSPERREPEAT ((int64_t)YEARSPERREPEAT * (int64_t)AVGSECSPERYEAR)

#define WRONG ((time_t)-1)

static int isleap(long y) { return y % 4 == 0 && (y % 100 != 0 || y % 400 == 0); }
static int is_leap(long y) { return isleap(y); }
static int is_digit(int c) { return (unsigned)c - '0' <= 9; }

static const int mon_lengths[2][MONSPERYEAR] = {{31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31},
						 {31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31}};
static const int year_lengths[2] = {DAYSPERNYEAR, DAYSPERLYEAR};

/* Wrapping arithmetic, as Apple's compiled code does it. */
static time_t wadd(time_t a, time_t b) { return (time_t)((uint64_t)a + (uint64_t)b); }
static time_t wsub(time_t a, time_t b) { return (time_t)((uint64_t)a - (uint64_t)b); }

/* ---- Zone state: Apple's struct state, field for field ---- */

struct ttinfo {
	long gmtoff; /* seconds east of UTC */
	int isdst;
	int abbrind; /* into chars */
	int isstd, isgmt;
};

struct lsinfo {
	time_t trans;
	long corr;
};

struct state {
	int leapcnt, timecnt, typecnt, charcnt;
	int goback, goahead; /* the list repeats every 400 years before or after itself */
	time_t ats[TZ_MAX_TIMES];
	unsigned char types[TZ_MAX_TIMES];
	struct ttinfo ttis[TZ_MAX_TYPES];
	char chars[512];
	struct lsinfo lsis[TZ_MAX_LEAPS];
};

/* ats[timecnt - 1]. With no changes macOS reads the 8 bytes just before
 * the list, which hold goback and goahead; so does this. */
static time_t last_at(const struct state *sp)
{
	if (sp->timecnt > 0)
		return sp->ats[sp->timecnt - 1];
	time_t v;
	memcpy(&v, (const char *)sp + offsetof(struct state, goback), sizeof v);
	return v;
}

static struct state lcl_state, gmt_state;
static struct state *const lclptr = &lcl_state, *const gmtptr = &gmt_state;
static int zone_lock;      /* lclptr, tzname and the rest */
static int gmt_lock, gmt_ready;
static int lcl_is_set;     /* 1: from TZ (lcl_TZname), -1: from /etc/localtime */
static char lcl_TZname[256];
static struct timespec last_default_mtime;

/* What tzname holds for a kind of time not seen, as on macOS. */
static char wildabbr[] = "   ";
static char gmt[] = "UTC";

API char *tzname[2] = {wildabbr, wildabbr};
API long timezone;
API int daylight;
static long altzone; /* the daylight offset, west of UTC, for strftime's %z */

/* ---- Zone files ---- */

static long detzcode(const char *p)
{
	const unsigned char *u = (const unsigned char *)p;
	return (int32_t)((uint32_t)u[0] << 24 | (uint32_t)u[1] << 16 | (uint32_t)u[2] << 8 | u[3]);
}

static time_t detzcode64(const char *p)
{
	const unsigned char *u = (const unsigned char *)p;
	uint64_t v = 0;
	for (int i = 0; i < 8; i++)
		v = v << 8 | u[i];
	return (time_t)v;
}

static int differ_by_repeat(time_t t1, time_t t0) { return wsub(t1, t0) == SECSPERREPEAT; }

static int typesequiv(const struct state *sp, int a, int b)
{
	if (a < 0 || a >= sp->typecnt || b < 0 || b >= sp->typecnt)
		return 0;
	const struct ttinfo *ap = &sp->ttis[a], *bp = &sp->ttis[b];
	return ap->gmtoff == bp->gmtoff && ap->isdst == bp->isdst && ap->isstd == bp->isstd && ap->isgmt == bp->isgmt &&
	       strcmp(&sp->chars[ap->abbrind], &sp->chars[bp->abbrind]) == 0;
}

struct tzhead {
	char magic[4], version[1], reserved[15];
	char ttisgmtcnt[4], ttisstdcnt[4], leapcnt[4], timecnt[4], typecnt[4], charcnt[4];
};

union tzbuf {
	struct tzhead head;
	char buf[2 * sizeof(struct tzhead) + 2 * sizeof(struct state) + 4 * TZ_MAX_TIMES];
};

static int tzparse(const char *name, struct state *sp, int lastditch);

/* Reads a zone file into sp; with doextend, adds its closing rule's changes. */
static int tzload(const char *name, struct state *sp, int doextend)
{
	union tzbuf *u = 0;
	const char *p;
	int i, fid, stored, nread, res = -1;

	sp->goback = sp->goahead = 0;
	if (!name)
		name = TZDEFAULT;
	{
		char *fullname = malloc(NAME_MAX_ + 1);
		if (!fullname)
			goto out;
		if (name[0] == ':')
			++name;
		int doaccess = name[0] == '/';
		if (!doaccess) {
			if (strlen(TZDIR) + 1 + strlen(name) >= NAME_MAX_) {
				free(fullname);
				return -1;
			}
			strcpy(fullname, TZDIR);
			strcat(fullname, "/");
			strcat(fullname, name);
			if (strchr(name, '.'))
				doaccess = 1;
			name = fullname;
		}
		if (doaccess && access(name, R_OK) != 0) {
			free(fullname);
			return -1;
		}
		if ((fid = open(name, O_RDONLY)) == -1) {
			free(fullname);
			return -1;
		}
		struct stat st;
		if (fstat(fid, &st) < 0 || !S_ISREG(st.st_mode)) {
			free(fullname);
			close(fid);
			return -1;
		}
		free(fullname);
	}
	u = malloc(sizeof *u);
	if (!u) {
		close(fid);
		goto out;
	}
	nread = (int)read(fid, u->buf, sizeof u->buf);
	if (close(fid) < 0 || nread <= 0)
		goto out;
	for (stored = 4; stored <= 8; stored *= 2) {
		int ttisstdcnt = (int)detzcode(u->head.ttisstdcnt);
		int ttisgmtcnt = (int)detzcode(u->head.ttisgmtcnt);
		sp->leapcnt = (int)detzcode(u->head.leapcnt);
		sp->timecnt = (int)detzcode(u->head.timecnt);
		sp->typecnt = (int)detzcode(u->head.typecnt);
		sp->charcnt = (int)detzcode(u->head.charcnt);
		p = u->head.charcnt + sizeof u->head.charcnt;
		if (sp->leapcnt < 0 || sp->leapcnt > TZ_MAX_LEAPS || sp->typecnt <= 0 || sp->typecnt > TZ_MAX_TYPES ||
		    sp->timecnt < 0 || sp->timecnt > TZ_MAX_TIMES || sp->charcnt < 0 || sp->charcnt > TZ_MAX_CHARS ||
		    (ttisstdcnt != sp->typecnt && ttisstdcnt != 0) || (ttisgmtcnt != sp->typecnt && ttisgmtcnt != 0))
			goto out;
		if (nread - (p - u->buf) < sp->timecnt * stored + sp->timecnt + sp->typecnt * 6 + sp->charcnt +
						sp->leapcnt * (stored + 4) + ttisstdcnt + ttisgmtcnt)
			goto out;
		for (i = 0; i < sp->timecnt; ++i) {
			sp->ats[i] = stored == 4 ? detzcode(p) : detzcode64(p);
			p += stored;
		}
		for (i = 0; i < sp->timecnt; ++i) {
			sp->types[i] = (unsigned char)*p++;
			if (sp->types[i] >= sp->typecnt)
				goto out;
		}
		for (i = 0; i < sp->typecnt; ++i) {
			struct ttinfo *tt = &sp->ttis[i];
			tt->gmtoff = detzcode(p);
			p += 4;
			tt->isdst = (unsigned char)*p++;
			if (tt->isdst != 0 && tt->isdst != 1)
				goto out;
			tt->abbrind = (unsigned char)*p++;
			if (tt->abbrind > sp->charcnt)
				goto out;
		}
		for (i = 0; i < sp->charcnt; ++i)
			sp->chars[i] = *p++;
		sp->chars[i] = '\0';
		for (i = 0; i < sp->leapcnt; ++i) {
			struct lsinfo *ls = &sp->lsis[i];
			ls->trans = stored == 4 ? detzcode(p) : detzcode64(p);
			p += stored;
			ls->corr = detzcode(p);
			p += 4;
		}
		for (i = 0; i < sp->typecnt; ++i) {
			struct ttinfo *tt = &sp->ttis[i];
			if (ttisstdcnt == 0)
				tt->isstd = 0;
			else {
				tt->isstd = *p++;
				if (tt->isstd != 1 && tt->isstd != 0)
					goto out;
			}
		}
		for (i = 0; i < sp->typecnt; ++i) {
			struct ttinfo *tt = &sp->ttis[i];
			if (ttisgmtcnt == 0)
				tt->isgmt = 0;
			else {
				tt->isgmt = *p++;
				if (tt->isgmt != 1 && tt->isgmt != 0)
					goto out;
			}
		}
		/* Out-of-order changes: keep the part before. */
		for (i = 0; i < sp->timecnt - 2; ++i)
			if (sp->ats[i] > sp->ats[i + 1]) {
				sp->timecnt = i + 1;
				break;
			}
		if (u->head.version[0] == '\0')
			break; /* an old file: 32-bit data only */
		nread -= (int)(p - u->buf);
		memmove(u->buf, p, (size_t)nread);
		if (stored >= (int)sizeof(time_t))
			break;
	}
	if (doextend && nread > 2 && u->buf[0] == '\n' && u->buf[nread - 1] == '\n' && sp->typecnt + 2 <= TZ_MAX_TYPES) {
		struct state *ts = calloc(1, sizeof *ts);
		if (!ts)
			goto out;
		u->buf[nread - 1] = '\0';
		int result = tzparse(&u->buf[1], ts, 0);
		if (result == 0 && ts->typecnt == 2 && sp->charcnt + ts->charcnt <= TZ_MAX_CHARS) {
			for (i = 0; i < 2; ++i)
				ts->ttis[i].abbrind += sp->charcnt;
			for (i = 0; i < ts->charcnt; ++i)
				sp->chars[sp->charcnt++] = ts->chars[i];
			i = 0;
			time_t last = last_at(sp);
			while (i < ts->timecnt && ts->ats[i] <= last)
				++i;
			while (i < ts->timecnt && sp->timecnt < TZ_MAX_TIMES) {
				sp->ats[sp->timecnt] = ts->ats[i];
				sp->types[sp->timecnt] = (unsigned char)(sp->typecnt + ts->types[i]);
				++sp->timecnt;
				++i;
			}
			sp->ttis[sp->typecnt++] = ts->ttis[0];
			sp->ttis[sp->typecnt++] = ts->ttis[1];
		}
		free(ts);
	}
	if (sp->timecnt > 1) {
		for (i = 1; i < sp->timecnt; ++i)
			if (typesequiv(sp, sp->types[i], sp->types[0]) && differ_by_repeat(sp->ats[i], sp->ats[0])) {
				sp->goback = 1;
				break;
			}
		for (i = sp->timecnt - 2; i >= 0; --i)
			if (typesequiv(sp, sp->types[sp->timecnt - 1], sp->types[i]) &&
			    differ_by_repeat(sp->ats[sp->timecnt - 1], sp->ats[i])) {
				sp->goahead = 1;
				break;
			}
	}
	res = 0;
out:
	free(u);
	return res;
}

/* ---- POSIX TZ rules ---- */

enum { JULIAN_DAY, DAY_OF_YEAR, MONTH_NTH_DAY_OF_WEEK };

struct rule {
	int type, day, week, mon;
	long time;
};

static const char *getzname(const char *s, const char **name, size_t *len)
{
	const char *ket;
	if (*s == '<' && (ket = strchr(s, '>')) != 0) {
		*name = s + 1;
		*len = (size_t)(ket - s - 1);
		return ket + 1;
	}
	*name = s;
	char c;
	while ((c = *s) != '\0' && !is_digit(c) && c != ',' && c != '-' && c != '+')
		++s;
	*len = (size_t)(s - *name);
	return s;
}

static const char *getqzname(const char *s, int delim)
{
	while (*s && *s != delim)
		++s;
	return s;
}

static const char *getnum(const char *s, int *nump, int min, int max)
{
	char c;
	if (!s || !is_digit(c = *s))
		return 0;
	int num = 0;
	do {
		num = num * 10 + (c - '0');
		if (num > max)
			return 0;
		c = *++s;
	} while (is_digit(c));
	if (num < min)
		return 0;
	*nump = num;
	return s;
}

static const char *getsecs(const char *s, long *secsp)
{
	int num;
	s = getnum(s, &num, 0, HOURSPERDAY * DAYSPERWEEK - 1);
	if (!s)
		return 0;
	*secsp = num * (long)SECSPERHOUR;
	if (*s == ':') {
		s = getnum(s + 1, &num, 0, MINSPERHOUR - 1);
		if (!s)
			return 0;
		*secsp += num * SECSPERMIN;
		if (*s == ':') {
			s = getnum(s + 1, &num, 0, SECSPERMIN);
			if (!s)
				return 0;
			*secsp += num;
		}
	}
	return s;
}

static const char *getoffset(const char *s, long *offsetp)
{
	int neg = 0;
	if (*s == '-') {
		neg = 1;
		++s;
	} else if (*s == '+')
		++s;
	s = getsecs(s, offsetp);
	if (!s)
		return 0;
	if (neg)
		*offsetp = -*offsetp;
	return s;
}

static const char *getrule(const char *s, struct rule *r)
{
	if (*s == 'J') {
		r->type = JULIAN_DAY;
		s = getnum(s + 1, &r->day, 1, DAYSPERNYEAR);
	} else if (*s == 'M') {
		r->type = MONTH_NTH_DAY_OF_WEEK;
		s = getnum(s + 1, &r->mon, 1, MONSPERYEAR);
		if (!s || *s++ != '.')
			return 0;
		s = getnum(s, &r->week, 1, 5);
		if (!s || *s++ != '.')
			return 0;
		s = getnum(s, &r->day, 0, DAYSPERWEEK - 1);
	} else if (is_digit(*s)) {
		r->type = DAY_OF_YEAR;
		s = getnum(s, &r->day, 0, DAYSPERLYEAR - 1);
	} else
		return 0;
	if (!s)
		return 0;
	if (*s == '/')
		s = getsecs(s + 1, &r->time);
	else
		r->time = 2 * SECSPERHOUR;
	return s;
}

/* When a rule takes effect in a year, given that year's January 1 (UTC). */
static time_t transtime(time_t janfirst, int year, const struct rule *r, long offset)
{
	int leapyear = isleap(year), i, d, m1, yy0, yy1, yy2, dow;
	time_t value = 0;
	switch (r->type) {
	case JULIAN_DAY:
		value = janfirst + (r->day - 1) * SECSPERDAY;
		if (leapyear && r->day >= 60)
			value += SECSPERDAY;
		break;
	case DAY_OF_YEAR:
		value = janfirst + r->day * SECSPERDAY;
		break;
	case MONTH_NTH_DAY_OF_WEEK:
		value = janfirst;
		for (i = 0; i < r->mon - 1; ++i)
			value += mon_lengths[leapyear][i] * SECSPERDAY;
		/* Zeller's congruence: the weekday of the month's first day. */
		m1 = (r->mon + 9) % 12 + 1;
		yy0 = r->mon <= 2 ? year - 1 : year;
		yy1 = yy0 / 100;
		yy2 = yy0 % 100;
		dow = ((26 * m1 - 2) / 10 + 1 + yy2 + yy2 / 4 + yy1 / 4 - 2 * yy1) % 7;
		if (dow < 0)
			dow += DAYSPERWEEK;
		d = r->day - dow;
		if (d < 0)
			d += DAYSPERWEEK;
		for (i = 1; i < r->week; ++i) {
			if (d + DAYSPERWEEK >= mon_lengths[leapyear][r->mon - 1])
				break;
			d += DAYSPERWEEK;
		}
		value += d * SECSPERDAY;
		break;
	}
	return value + r->time + offset;
}

/* A POSIX TZ string into sp. lastditch takes the whole name as a zone at UTC. */
static int tzparse(const char *name, struct state *sp, int lastditch)
{
	const char *stdname, *dstname = 0;
	size_t stdlen, dstlen;
	long stdoffset, dstoffset;
	int load_result;

	if (lastditch) {
		stdname = name;
		stdlen = strlen(name);
		name += stdlen;
		if (stdlen >= sizeof sp->chars)
			stdlen = sizeof sp->chars - 1;
		stdoffset = 0;
	} else {
		name = getzname(name, &stdname, &stdlen);
		if (*name == '\0')
			return -1;
		name = getoffset(name, &stdoffset);
		if (!name)
			return -1;
	}
	load_result = tzload(TZDEFRULES, sp, 0);
	if (load_result != 0)
		sp->leapcnt = 0;
	if (*name != '\0') {
		if (*name == '<') {
			dstname = ++name;
			name = getqzname(name, '>');
			if (*name != '>')
				return -1;
			dstlen = (size_t)(name - dstname);
			name++;
		} else {
			dstname = name;
			name = getzname(name, &dstname, &dstlen);
		}
		if (*name != '\0' && *name != ',' && *name != ';') {
			name = getoffset(name, &dstoffset);
			if (!name)
				return -1;
		} else
			dstoffset = stdoffset - SECSPERHOUR;
		if (*name == '\0' && load_result != 0)
			name = TZDEFRULESTRING;
		if (*name == ',' || *name == ';') {
			struct rule start, end;
			++name;
			if (!(name = getrule(name, &start)))
				return -1;
			if (*name++ != ',')
				return -1;
			if (!(name = getrule(name, &end)))
				return -1;
			if (*name != '\0')
				return -1;
			sp->typecnt = 2;
			sp->ttis[0].gmtoff = -dstoffset;
			sp->ttis[0].isdst = 1;
			sp->ttis[0].abbrind = (int)stdlen + 1;
			sp->ttis[1].gmtoff = -stdoffset;
			sp->ttis[1].isdst = 0;
			sp->ttis[1].abbrind = 0;
			/* Two changes a year from 1970 until the list is full. */
			time_t *atp = sp->ats, janfirst = 0;
			unsigned char *typep = sp->types;
			sp->timecnt = 0;
			for (int year = EPOCH_YEAR; sp->timecnt + 2 <= TZ_MAX_TIMES; ++year) {
				time_t starttime = transtime(janfirst, year, &start, stdoffset);
				time_t endtime = transtime(janfirst, year, &end, dstoffset);
				if (starttime > endtime) {
					*atp++ = endtime;
					*typep++ = 1;
					*atp++ = starttime;
					*typep++ = 0;
				} else {
					*atp++ = starttime;
					*typep++ = 0;
					*atp++ = endtime;
					*typep++ = 1;
				}
				sp->timecnt += 2;
				time_t newfirst = janfirst + year_lengths[isleap(year)] * SECSPERDAY;
				if (newfirst <= janfirst)
					break;
				janfirst = newfirst;
			}
		} else {
			/* No dates: posixrules' changes, moved to these offsets. */
			long theirstdoffset = 0, theirdstoffset = 0, theiroffset;
			int isdst, i, j;
			if (*name != '\0')
				return -1;
			for (i = 0; i < sp->timecnt; ++i) {
				j = sp->types[i];
				if (!sp->ttis[j].isdst) {
					theirstdoffset = -sp->ttis[j].gmtoff;
					break;
				}
			}
			for (i = 0; i < sp->timecnt; ++i) {
				j = sp->types[i];
				if (sp->ttis[j].isdst) {
					theirdstoffset = -sp->ttis[j].gmtoff;
					break;
				}
			}
			isdst = 0;
			theiroffset = theirstdoffset;
			for (i = 0; i < sp->timecnt; ++i) {
				j = sp->types[i];
				sp->types[i] = (unsigned char)sp->ttis[j].isdst;
				if (!sp->ttis[j].isgmt) {
					if (isdst && !sp->ttis[j].isstd)
						sp->ats[i] += dstoffset - theirdstoffset;
					else
						sp->ats[i] += stdoffset - theirstdoffset;
				}
				theiroffset = -sp->ttis[j].gmtoff;
				if (sp->ttis[j].isdst)
					theirdstoffset = theiroffset;
				else
					theirstdoffset = theiroffset;
			}
			(void)theiroffset;
			sp->ttis[0].gmtoff = -stdoffset;
			sp->ttis[0].isdst = 0;
			sp->ttis[0].abbrind = 0;
			sp->ttis[1].gmtoff = -dstoffset;
			sp->ttis[1].isdst = 1;
			sp->ttis[1].abbrind = (int)stdlen + 1;
			sp->typecnt = 2;
		}
	} else {
		dstlen = 0;
		sp->typecnt = 1;
		sp->timecnt = 0;
		sp->ttis[0].gmtoff = -stdoffset;
		sp->ttis[0].isdst = 0;
		sp->ttis[0].abbrind = 0;
	}
	sp->charcnt = (int)stdlen + 1;
	if (dstlen != 0)
		sp->charcnt += (int)dstlen + 1;
	if ((size_t)sp->charcnt > sizeof sp->chars)
		return -1;
	char *cp = sp->chars;
	strncpy(cp, stdname, stdlen);
	cp += stdlen;
	*cp++ = '\0';
	if (dstlen != 0) {
		strncpy(cp, dstname, dstlen);
		cp[dstlen] = '\0';
	}
	return 0;
}

static void gmtload(struct state *sp)
{
	if (tzload(gmt, sp, 1) != 0)
		(void)tzparse(gmt, sp, 1);
}

/* tzname, timezone, altzone and daylight from the newest changes back. */
static void settzname(void)
{
	struct state *sp = lclptr;
	enum { NEED_STD = 1, NEED_DST = 2, NEED_DAYLIGHT = 4 };
	const unsigned char *types;
	int i, need;

	tzname[0] = tzname[1] = wildabbr;
	daylight = 0;
	timezone = 0;
	altzone = 0;
	if (sp->timecnt == 0 && sp->typecnt == 1) {
		i = 0;
		types = (const unsigned char *)""; /* type 0 */
	} else {
		i = sp->timecnt - 1;
		types = sp->types;
	}
	for (need = NEED_STD | NEED_DST | NEED_DAYLIGHT; i >= 0 && need; --i) {
		const struct ttinfo *tt = &sp->ttis[types[i]];
		if ((need & NEED_DAYLIGHT) && tt->isdst) {
			need &= ~NEED_DAYLIGHT;
			daylight = 1;
		}
		if (tt->isdst) {
			if (need & NEED_DST) {
				need &= ~NEED_DST;
				tzname[1] = &sp->chars[tt->abbrind];
				altzone = -tt->gmtoff;
			}
		} else if (need & NEED_STD) {
			need &= ~NEED_STD;
			tzname[0] = &sp->chars[tt->abbrind];
			timezone = -tt->gmtoff;
		}
		if (i == 0) {
			if (need & NEED_DST)
				altzone = -tt->gmtoff;
			if (need & NEED_STD)
				timezone = -tt->gmtoff;
		}
	}
	/* Scrub the abbreviations: odd characters, then long names. */
	for (i = 0; i < sp->charcnt; ++i)
		if (!strchr(TZ_ABBR_CHAR_SET, sp->chars[i]))
			sp->chars[i] = '_';
	for (i = 0; i < sp->typecnt; ++i) {
		char *cp = &sp->chars[sp->ttis[i].abbrind];
		if (strlen(cp) > TZ_ABBR_MAX_LEN && strcmp(cp, GRANDPARENTED) != 0)
			cp[TZ_ABBR_MAX_LEN] = '\0';
	}
}

/* The zone /etc/localtime names, reloaded when that link changes. */
static void tzsetwall_locked(void)
{
	struct stat st;
	if (lstat(TZDEFAULT, &st) == 0) {
		if (st.st_mtimespec.tv_sec > last_default_mtime.tv_sec ||
		    (st.st_mtimespec.tv_sec == last_default_mtime.tv_sec &&
		     st.st_mtimespec.tv_nsec > last_default_mtime.tv_nsec))
			lcl_is_set = 0;
		last_default_mtime = st.st_mtimespec;
	}
	if (lcl_is_set < 0)
		return;
	lcl_is_set = -1;
	if (tzload(0, lclptr, 1) != 0) {
		last_default_mtime = (struct timespec){0, 0};
		gmtload(lclptr);
	}
	settzname();
}

/* tzset with zone_lock held: TZ's zone, loaded again only when TZ changes. */
static void tzset_locked(void)
{
	const char *name = getenv("TZ");
	if (!name) {
		tzsetwall_locked();
		return;
	}
	if (lcl_is_set > 0 && strcmp(lcl_TZname, name) == 0)
		return;
	lcl_is_set = strlen(name) < sizeof lcl_TZname;
	if (lcl_is_set)
		strcpy(lcl_TZname, name);
	if (*name == '\0') {
		/* UTC, quickly: no types at all, the name "UTC". */
		lclptr->leapcnt = 0;
		lclptr->timecnt = 0;
		lclptr->typecnt = 0;
		lclptr->ttis[0].isdst = 0;
		lclptr->ttis[0].gmtoff = 0;
		lclptr->ttis[0].abbrind = 0;
		strcpy(lclptr->chars, gmt);
	} else if (tzload(name, lclptr, 1) != 0)
		if (name[0] == ':' || tzparse(name, lclptr, 0) != 0)
			gmtload(lclptr);
	settzname();
}

API void tzset(void)
{
	__anuvad_lock(&zone_lock);
	tzset_locked();
	__anuvad_unlock(&zone_lock);
}

API void tzsetwall(void)
{
	__anuvad_lock(&zone_lock);
	tzsetwall_locked();
	__anuvad_unlock(&zone_lock);
}

/* ---- Broken-down time ---- */

static long leaps_thru(long y) { return y / 4 - y / 100 + y / 400; }
static long leaps_thru_end_of(long y) { return y >= 0 ? leaps_thru(y) : leaps_thru(y + 1) - 1; }

/* Seconds since the epoch plus offset into tm, leap seconds counted. */
static struct tm *timesub(const time_t *timep, long offset, const struct state *sp, struct tm *tmp)
{
	long days, rem, y, corr = 0;
	int yleap, hit = 0, i = sp ? sp->leapcnt : 0;
	while (--i >= 0) {
		const struct lsinfo *lp = &sp->lsis[i];
		if (*timep >= lp->trans) {
			if (*timep == lp->trans) {
				hit = (i == 0 && lp->corr > 0) || lp->corr > sp->lsis[i - 1].corr;
				if (hit)
					while (i > 0 && sp->lsis[i].trans == sp->lsis[i - 1].trans + 1 &&
					       sp->lsis[i].corr == sp->lsis[i - 1].corr + 1) {
						++hit;
						--i;
					}
			}
			corr = lp->corr;
			break;
		}
	}
	days = *timep / SECSPERDAY;
	rem = *timep % SECSPERDAY;
	rem += offset - corr;
	while (rem < 0) {
		rem += SECSPERDAY;
		--days;
	}
	while (rem >= SECSPERDAY) {
		rem -= SECSPERDAY;
		++days;
	}
	tmp->tm_hour = (int)(rem / SECSPERHOUR);
	rem = rem % SECSPERHOUR;
	tmp->tm_min = (int)(rem / SECSPERMIN);
	tmp->tm_sec = (int)(rem % SECSPERMIN) + hit; /* a leap second is :60 */
	tmp->tm_wday = (int)((EPOCH_WDAY + days) % DAYSPERWEEK);
	if (tmp->tm_wday < 0)
		tmp->tm_wday += DAYSPERWEEK;
	y = EPOCH_YEAR;
	while (days < 0 || days >= (long)year_lengths[yleap = isleap(y)]) {
		long newy = y + days / DAYSPERNYEAR;
		if (days < 0)
			--newy;
		days -= (newy - y) * DAYSPERNYEAR + leaps_thru_end_of(newy - 1) - leaps_thru_end_of(y - 1);
		y = newy;
	}
	y -= TM_YEAR_BASE;
	if (y < INT_MIN || y > INT_MAX) {
		errno = EOVERFLOW;
		return 0;
	}
	tmp->tm_year = (int)y;
	tmp->tm_yday = (int)days;
	const int *ip = mon_lengths[yleap];
	for (tmp->tm_mon = 0; days >= (long)ip[tmp->tm_mon]; ++tmp->tm_mon)
		days -= ip[tmp->tm_mon];
	tmp->tm_mday = (int)(days + 1);
	tmp->tm_isdst = 0;
	tmp->tm_gmtoff = offset;
	return tmp;
}

/* localtime with zone_lock held. */
static struct tm *localsub(const time_t *timep, long offset, struct tm *tmp)
{
	struct state *sp = lclptr;
	const time_t t = *timep;
	int i;

	if ((sp->goback && t < sp->ats[0]) || (sp->goahead && t > last_at(sp))) {
		/* Outside a list that repeats: the same time some 400-year cycles in. */
		time_t newt = t, seconds;
		if (t < sp->ats[0])
			seconds = wsub(sp->ats[0], t);
		else
			seconds = wsub(t, last_at(sp));
		--seconds;
		time_t icycles = seconds / YEARSPERREPEAT / AVGSECSPERYEAR + 1;
		seconds = (time_t)((uint64_t)icycles * YEARSPERREPEAT * AVGSECSPERYEAR);
		if (t < sp->ats[0])
			newt = wadd(newt, seconds);
		else
			newt = wsub(newt, seconds);
		if (newt < sp->ats[0] || newt > last_at(sp))
			return 0;
		struct tm *result = localsub(&newt, offset, tmp);
		if (result == tmp) {
			time_t newy = tmp->tm_year;
			if (t < sp->ats[0])
				newy = wsub(newy, (time_t)((uint64_t)icycles * YEARSPERREPEAT));
			else
				newy = wadd(newy, (time_t)((uint64_t)icycles * YEARSPERREPEAT));
			tmp->tm_year = (int)newy;
			if (tmp->tm_year != newy)
				return 0;
		}
		return result;
	}
	if (sp->timecnt == 0 || t < sp->ats[0]) {
		/* Before the first change: the first standard type. */
		i = 0;
		while (sp->ttis[i].isdst)
			if (++i >= sp->typecnt) {
				i = 0;
				break;
			}
	} else {
		int lo = 1, hi = sp->timecnt;
		while (lo < hi) {
			int mid = (lo + hi) >> 1;
			if (t < sp->ats[mid])
				hi = mid;
			else
				lo = mid + 1;
		}
		i = sp->types[lo - 1];
	}
	const struct ttinfo *tt = &sp->ttis[i];
	if (!timesub(&t, tt->gmtoff, sp, tmp))
		return 0;
	tmp->tm_isdst = tt->isdst;
	tzname[tmp->tm_isdst] = &sp->chars[tt->abbrind];
	tmp->tm_zone = &sp->chars[tt->abbrind];
	return tmp;
}

static void gmt_init(void)
{
	if (__atomic_load_n(&gmt_ready, __ATOMIC_ACQUIRE))
		return;
	__anuvad_lock(&gmt_lock);
	if (!gmt_ready) {
		gmtload(gmtptr);
		__atomic_store_n(&gmt_ready, 1, __ATOMIC_RELEASE);
	}
	__anuvad_unlock(&gmt_lock);
}

static struct tm *gmtsub(const time_t *timep, long offset, struct tm *tmp)
{
	gmt_init();
	if (!timesub(timep, offset, gmtptr, tmp))
		return 0;
	tmp->tm_zone = offset ? wildabbr : gmtptr->chars;
	return tmp;
}

/* localtime's and gmtime's results: one shared buffer on the main thread
 * (macOS's until a program starts threads), one each per other thread,
 * kept in Apple's slots for them (__PTK_LIBC_LOCALTIME_KEY, _GMTIME_KEY). */
static struct tm shared_tm;

static struct tm *result_tm(int slot)
{
	struct anuvad_thread *self = __anuvad_self();
	if (!self->map)
		return &shared_tm;
	static int keyed;
	if (!__atomic_exchange_n(&keyed, 1, __ATOMIC_ACQ_REL)) {
		pthread_key_init_np(12, free);
		pthread_key_init_np(13, free);
	}
	struct tm *p = self->tsd[slot];
	if (!p) {
		p = malloc(sizeof *p);
		self->tsd[slot] = p;
	}
	return p;
}

API struct tm *localtime_r(const time_t *restrict t, struct tm *restrict tm)
{
	__anuvad_lock(&zone_lock);
	tzset_locked();
	tm = localsub(t, 0, tm);
	__anuvad_unlock(&zone_lock);
	return tm;
}

API struct tm *localtime(const time_t *t)
{
	struct tm *tm = result_tm(12);
	return tm ? localtime_r(t, tm) : 0;
}

API struct tm *gmtime_r(const time_t *restrict t, struct tm *restrict tm) { return gmtsub(t, 0, tm); }

API struct tm *gmtime(const time_t *t)
{
	struct tm *tm = result_tm(13);
	return tm ? gmtsub(t, 0, tm) : 0;
}

API struct tm *offtime(const time_t *t, long offset) { return gmtsub(t, offset, &shared_tm); }

/* ---- mktime and the rest: tzcode's binary search ---- */

typedef struct tm *(*convert_fn)(const time_t *, long, struct tm *);

static int increment_overflow(int *number, int delta) { return __builtin_add_overflow(*number, delta, number); }
static int long_increment_overflow(long *number, int delta) { return __builtin_add_overflow(*number, (long)delta, number); }

static int normalize_overflow(int *tensptr, int *unitsptr, int base)
{
	int tensdelta = *unitsptr >= 0 ? *unitsptr / base : -1 - (-1 - *unitsptr) / base;
	*unitsptr -= tensdelta * base;
	return increment_overflow(tensptr, tensdelta);
}

static int long_normalize_overflow(long *tensptr, int *unitsptr, int base)
{
	int tensdelta = *unitsptr >= 0 ? *unitsptr / base : -1 - (-1 - *unitsptr) / base;
	*unitsptr -= tensdelta * base;
	return long_increment_overflow(tensptr, tensdelta);
}

static int tmcomp(const struct tm *a, const struct tm *b)
{
	if (a->tm_year != b->tm_year)
		return a->tm_year > b->tm_year ? 1 : -1;
	int r;
	if ((r = a->tm_mon - b->tm_mon) == 0 && (r = a->tm_mday - b->tm_mday) == 0 && (r = a->tm_hour - b->tm_hour) == 0 &&
	    (r = a->tm_min - b->tm_min) == 0)
		r = a->tm_sec - b->tm_sec;
	return r;
}

static time_t time2sub(struct tm *tmp, convert_fn funcp, long offset, int *okayp, int do_norm_secs, int unix03)
{
	const struct state *sp;
	int dir, i, j, saved_seconds;
	long li, y;
	time_t lo, hi, newt, t;
	struct tm yourtm, mytm;

	*okayp = 0;
	yourtm = *tmp;
	if (do_norm_secs && normalize_overflow(&yourtm.tm_min, &yourtm.tm_sec, SECSPERMIN))
		return WRONG;
	if (normalize_overflow(&yourtm.tm_hour, &yourtm.tm_min, MINSPERHOUR))
		return WRONG;
	if (normalize_overflow(&yourtm.tm_mday, &yourtm.tm_hour, HOURSPERDAY))
		return WRONG;
	y = yourtm.tm_year;
	if (long_normalize_overflow(&y, &yourtm.tm_mon, MONSPERYEAR))
		return WRONG;
	if (long_increment_overflow(&y, TM_YEAR_BASE))
		return WRONG;
	while (yourtm.tm_mday <= 0) {
		if (long_increment_overflow(&y, -1))
			return WRONG;
		li = y + (1 < yourtm.tm_mon);
		yourtm.tm_mday += year_lengths[isleap(li)];
	}
	while (yourtm.tm_mday > DAYSPERLYEAR) {
		li = y + (1 < yourtm.tm_mon);
		yourtm.tm_mday -= year_lengths[isleap(li)];
		if (long_increment_overflow(&y, 1))
			return WRONG;
	}
	for (;;) {
		i = mon_lengths[isleap(y)][yourtm.tm_mon];
		if (yourtm.tm_mday <= i)
			break;
		yourtm.tm_mday -= i;
		if (++yourtm.tm_mon >= MONSPERYEAR) {
			yourtm.tm_mon = 0;
			if (long_increment_overflow(&y, 1))
				return WRONG;
		}
	}
	if (long_increment_overflow(&y, -TM_YEAR_BASE))
		return WRONG;
	yourtm.tm_year = (int)y;
	if (yourtm.tm_year != y)
		return WRONG;
	if (yourtm.tm_year < 0) /* macOS takes no year before 1900 */
		return WRONG;
	if (yourtm.tm_sec >= 0 && yourtm.tm_sec < SECSPERMIN)
		saved_seconds = 0;
	else if (y + TM_YEAR_BASE < EPOCH_YEAR) {
		if (increment_overflow(&yourtm.tm_sec, 1 - SECSPERMIN))
			return WRONG;
		saved_seconds = yourtm.tm_sec;
		yourtm.tm_sec = SECSPERMIN - 1;
	} else {
		saved_seconds = yourtm.tm_sec;
		yourtm.tm_sec = 0;
	}
	lo = INT64_MIN;
	hi = INT64_MAX;
	for (;;) {
		t = lo / 2 + hi / 2;
		if (t < lo)
			t = lo;
		else if (t > hi)
			t = hi;
		if (!funcp(&t, offset, &mytm))
			dir = t > 0 ? 1 : -1; /* too far out for a struct tm */
		else
			dir = tmcomp(&mytm, &yourtm);
		if (dir != 0) {
			if (t == lo) {
				if (t == INT64_MAX)
					return WRONG;
				++t;
				++lo;
			} else if (t == hi) {
				if (t == INT64_MIN)
					return WRONG;
				--t;
				--hi;
			}
			if (lo > hi)
				return WRONG;
			if (dir > 0)
				hi = t;
			else
				lo = t;
			continue;
		}
		sp = funcp == localsub ? lclptr : gmtptr;
		if (unix03 && sp->typecnt == 1 && yourtm.tm_isdst > 0)
			yourtm.tm_isdst = 0; /* a zone with one kind of time has no other */
		if (yourtm.tm_isdst < 0 || mytm.tm_isdst == yourtm.tm_isdst)
			break;
		/* The right time but the wrong kind: look for the right time of the right kind. */
		for (i = sp->typecnt - 1; i >= 0; --i) {
			if (sp->ttis[i].isdst != yourtm.tm_isdst)
				continue;
			for (j = sp->typecnt - 1; j >= 0; --j) {
				if (sp->ttis[j].isdst == yourtm.tm_isdst)
					continue;
				newt = wadd(t, sp->ttis[j].gmtoff - sp->ttis[i].gmtoff);
				if (!funcp(&newt, offset, &mytm))
					continue;
				if (tmcomp(&mytm, &yourtm) != 0)
					continue;
				if (mytm.tm_isdst != yourtm.tm_isdst)
					continue;
				t = newt;
				goto label;
			}
		}
		return WRONG;
	}
label:
	if (__builtin_add_overflow(t, (time_t)saved_seconds, &newt))
		return WRONG;
	t = newt;
	if (!funcp(&t, offset, tmp))
		return WRONG;
	*okayp = 1;
	return t;
}

/* First as given (a leap second's :60 kept), then with the seconds carried. */
static time_t time2(struct tm *tmp, convert_fn funcp, long offset, int *okayp, int unix03)
{
	time_t t = time2sub(tmp, funcp, offset, okayp, 0, unix03);
	return *okayp ? t : time2sub(tmp, funcp, offset, okayp, 1, unix03);
}

static time_t time1(struct tm *tmp, convert_fn funcp, long offset, int unix03)
{
	const struct state *sp;
	int samei, otheri, sameind, otherind, i, nseen, okay;
	unsigned char seen[TZ_MAX_TYPES];
	int types[TZ_MAX_TYPES];
	time_t t;

	if (!tmp) {
		errno = EINVAL;
		return WRONG;
	}
	if (tmp->tm_isdst > 1)
		tmp->tm_isdst = 1;
	t = time2(tmp, funcp, offset, &okay, unix03);
	if (okay)
		return t;
	if (tmp->tm_isdst < 0)
		tmp->tm_isdst = 0; /* standard time, and try again (tzcode's PCTS) */
	/* Perhaps the caller did arithmetic on a time of the other kind:
	 * shift by each difference between kinds the zone has used. */
	sp = funcp == localsub ? lclptr : gmtptr;
	for (i = 0; i < sp->typecnt; ++i)
		seen[i] = 0;
	nseen = 0;
	for (i = sp->timecnt - 1; i >= 0; --i)
		if (!seen[sp->types[i]]) {
			seen[sp->types[i]] = 1;
			types[nseen++] = sp->types[i];
		}
	for (sameind = 0; sameind < nseen; ++sameind) {
		samei = types[sameind];
		if (sp->ttis[samei].isdst != tmp->tm_isdst)
			continue;
		for (otherind = 0; otherind < nseen; ++otherind) {
			otheri = types[otherind];
			if (sp->ttis[otheri].isdst == tmp->tm_isdst)
				continue;
			tmp->tm_sec += (int)(sp->ttis[otheri].gmtoff - sp->ttis[samei].gmtoff);
			tmp->tm_isdst = !tmp->tm_isdst;
			t = time2(tmp, funcp, offset, &okay, unix03);
			if (okay)
				return t;
			tmp->tm_sec -= (int)(sp->ttis[otheri].gmtoff - sp->ttis[samei].gmtoff);
			tmp->tm_isdst = !tmp->tm_isdst;
		}
	}
	return WRONG;
}

API time_t mktime(struct tm *tmp)
{
	int serrno = errno; /* macOS's mktime leaves errno alone */
	__anuvad_lock(&zone_lock);
	tzset_locked();
	time_t t = time1(tmp, localsub, 0, 1);
	__anuvad_unlock(&zone_lock);
	errno = serrno;
	return t;
}

API time_t timelocal(struct tm *tmp)
{
	if (tmp)
		tmp->tm_isdst = -1;
	return mktime(tmp);
}

API time_t timegm(struct tm *tmp)
{
	if (tmp)
		tmp->tm_isdst = 0;
	return time1(tmp, gmtsub, 0, 1);
}

API time_t timeoff(struct tm *tmp, long offset)
{
	if (tmp)
		tmp->tm_isdst = 0;
	return time1(tmp, gmtsub, offset, 1);
}

/* Leap seconds, for zones (the right/ ones) that count them. */
static long leapcorr(const time_t *t)
{
	for (int i = lclptr->leapcnt; --i >= 0;)
		if (*t >= lclptr->lsis[i].trans)
			return lclptr->lsis[i].corr;
	return 0;
}

API time_t time2posix(time_t t)
{
	tzset();
	return t - leapcorr(&t);
}

API time_t posix2time(time_t t)
{
	tzset();
	time_t x = t + leapcorr(&t), y = x - leapcorr(&x);
	if (y < t) {
		do {
			x++;
			y = x - leapcorr(&x);
		} while (y < t);
		if (t != y)
			return x - 1;
	} else if (y > t) {
		do {
			--x;
			y = x - leapcorr(&x);
		} while (y > t);
		if (t != y)
			return x + 1;
	}
	return x;
}

API double difftime(time_t a, time_t b) { return (double)a - (double)b; }

API clock_t clock(void)
{
	struct timespec ts;
	if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &ts))
		return (clock_t)-1;
	return (clock_t)(ts.tv_sec * CLOCKS_PER_SEC + ts.tv_nsec / (1000000000 / CLOCKS_PER_SEC));
}

/* ---- Text: asctime and strftime, as macOS's (FreeBSD's, tzcode's) ---- */

static const char *const days[] = {"Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"};
static const char *const months[] = {"January", "February", "March", "April", "May", "June", "July",
				     "August", "September", "October", "November", "December"};

static char asctime_buf[64];

API char *asctime_r(const struct tm *tm, char *buf)
{
	char year[32], result[96];
	strftime(year, sizeof year, "%Y", tm);
	const char *wn = tm->tm_wday < 0 || tm->tm_wday > 6 ? "???" : days[tm->tm_wday];
	const char *mn = tm->tm_mon < 0 || tm->tm_mon > 11 ? "???" : months[tm->tm_mon];
	snprintf(result, sizeof result,
		 strlen(year) <= 4 ? "%.3s %.3s%3d %.2d:%.2d:%.2d %-4s\n" : "%.3s %.3s%3d %.2d:%.2d:%.2d     %s\n", wn, mn,
		 tm->tm_mday, tm->tm_hour, tm->tm_min, tm->tm_sec, year);
	/* asctime's own buffer takes anything; a caller's holds 26 bytes. */
	if (strlen(result) < 26 || buf == asctime_buf)
		return strcpy(buf, result);
	errno = EOVERFLOW;
	return 0;
}

API char *asctime(const struct tm *tm) { return asctime_r(tm, asctime_buf); }

API char *ctime_r(const time_t *t, char *buf)
{
	struct tm tm;
	return localtime_r(t, &tm) ? asctime_r(&tm, buf) : 0;
}

/* As macOS: localtime's own buffer, then asctime's. */
API char *ctime(const time_t *t)
{
	struct tm *tm = localtime(t);
	return tm ? asctime(tm) : 0;
}

struct out {
	char *p;
	size_t left;
	int full;
};

static void put(struct out *o, const char *s, size_t n)
{
	if (n >= o->left) {
		o->full = 1;
		n = o->left ? o->left - 1 : 0;
	}
	memcpy(o->p, s, n);
	o->p += n;
	o->left -= n;
}

static void puts_(struct out *o, const char *s) { put(o, s, strlen(s)); }

static void putf(struct out *o, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
static void putf(struct out *o, const char *fmt, ...)
{
	char b[64];
	va_list ap;
	va_start(ap, fmt);
	int n = vsnprintf(b, sizeof b, fmt, ap);
	va_end(ap);
	put(o, b, (size_t)n);
}

/* The padding flags - _ 0 for each kind of number (rows), as macOS has them. */
enum { P_TWO, P_SPACE2, P_THREE, P_FOUR };
static const char *const padfmt[4][4] = {
	{"%02d", "%d", "%2d", "%02d"},
	{"%2d", "%d", "%2d", "%02d"},
	{"%03d", "%d", "%3d", "%03d"},
	{"%04d", "%d", "%4d", "%04d"},
};

static void num(struct out *o, int v, int row, int pad) { putf(o, padfmt[row][pad], v); }

/* Years without overflow: century and year in it, from tm_year and 1900. */
static void yconv(struct out *o, int a, int b, int top, int yy)
{
	int trail = a % 100 + b % 100;
	int lead = a / 100 + b / 100 + trail / 100;
	trail %= 100;
	if (trail < 0 && lead > 0) {
		trail += 100;
		lead--;
	} else if (lead < 0 && trail > 0) {
		trail -= 100;
		lead++;
	}
	if (top) {
		if (lead == 0 && trail < 0)
			puts_(o, "-0");
		else
			putf(o, "%02d", lead);
	}
	if (yy)
		putf(o, "%02d", trail < 0 ? -trail : trail);
}

static int leap_sum(int a, int b)
{
	long y = (long)a % 400 + (long)b % 400;
	return is_leap(y);
}

static void format(struct out *o, const char *f, const struct tm *t)
{
	for (; *f && !o->full; f++) {
		if (*f != '%') {
			put(o, f, 1);
			continue;
		}
		int pad = 0; /* default, -, _, 0 */
	again:
		f++;
		switch (*f) {
		case '\0':
			put(o, "%", 1);
			f--;
			break;
		case 'A': puts_(o, t->tm_wday < 0 || t->tm_wday > 6 ? "?" : days[t->tm_wday]); break;
		case 'a': if (t->tm_wday < 0 || t->tm_wday > 6) puts_(o, "?"); else put(o, days[t->tm_wday], 3); break;
		case 'B': puts_(o, t->tm_mon < 0 || t->tm_mon > 11 ? "?" : months[t->tm_mon]); break;
		case 'b': case 'h': if (t->tm_mon < 0 || t->tm_mon > 11) puts_(o, "?"); else put(o, months[t->tm_mon], 3); break;
		case 'C': yconv(o, t->tm_year, 1900, 1, 0); break;
		case 'c': format(o, "%a %b %e %H:%M:%S %Y", t); break;
		case 'D': format(o, "%m/%d/%y", t); break;
		case 'd': num(o, t->tm_mday, P_TWO, pad); break;
		case 'E': case 'O': goto again;
		case 'e': num(o, t->tm_mday, P_SPACE2, pad); break;
		case 'F': format(o, "%Y-%m-%d", t); break;
		case 'H': num(o, t->tm_hour, P_TWO, pad); break;
		case 'I': num(o, t->tm_hour % 12 ? t->tm_hour % 12 : 12, P_TWO, pad); break;
		case 'j': num(o, t->tm_yday + 1, P_THREE, pad); break;
		case 'k': num(o, t->tm_hour, P_SPACE2, pad); break;
		case 'l': num(o, t->tm_hour % 12 ? t->tm_hour % 12 : 12, P_SPACE2, pad); break;
		case 'M': num(o, t->tm_min, P_TWO, pad); break;
		case 'm': num(o, t->tm_mon + 1, P_TWO, pad); break;
		case 'n': put(o, "\n", 1); break;
		case 'p': puts_(o, t->tm_hour >= 12 ? "PM" : "AM"); break;
		case 'R': format(o, "%H:%M", t); break;
		case 'r': format(o, "%I:%M:%S %p", t); break;
		case 'S': num(o, t->tm_sec, P_TWO, pad); break;
		case 's': {
			struct tm copy = *t;
			putf(o, "%ld", (long)mktime(&copy));
			break;
		}
		case 'T': format(o, "%H:%M:%S", t); break;
		case 't': put(o, "\t", 1); break;
		case 'U': num(o, (t->tm_yday + 7 - t->tm_wday) / 7, P_TWO, pad); break;
		case 'u': putf(o, "%d", t->tm_wday == 0 ? 7 : t->tm_wday); break;
		case 'G': case 'g': case 'V': {
			/* ISO 8601 weeks, as tzcode works them out. */
			int year = t->tm_year, base = 1900, yday = t->tm_yday, wday = t->tm_wday, w;
			for (;;) {
				int len = leap_sum(year, base) ? 366 : 365;
				int bot = ((yday + 11 - wday) % 7) - 3; /* the yday (-3 to 3) this ISO year starts on */
				int top = bot - (len % 7);
				if (top < -3)
					top += 7;
				top += len;
				if (yday >= top) {
					base++;
					w = 1;
					break;
				}
				if (yday >= bot) {
					w = 1 + (yday - bot) / 7;
					break;
				}
				base--;
				yday += leap_sum(year, base) ? 366 : 365;
			}
			if (*f == 'V')
				num(o, w, P_TWO, pad);
			else
				yconv(o, year, base, *f == 'G', 1);
			break;
		}
		case 'v': format(o, "%e-%b-%Y", t); break;
		case 'W': num(o, (t->tm_yday + 7 - (t->tm_wday ? t->tm_wday - 1 : 6)) / 7, P_TWO, pad); break;
		case 'w': putf(o, "%d", t->tm_wday); break;
		case 'X': format(o, "%H:%M:%S", t); break;
		case 'x': format(o, "%m/%d/%y", t); break;
		case 'y': yconv(o, t->tm_year, 1900, 0, 1); break;
		case 'Y': yconv(o, t->tm_year, 1900, 1, 1); break;
		case 'Z':
			if (t->tm_zone)
				puts_(o, t->tm_zone);
			else if (t->tm_isdst >= 0)
				puts_(o, tzname[t->tm_isdst != 0]);
			break;
		case 'z': {
			/* From the zone, not tm_gmtoff, as macOS does; nothing if tm_isdst < 0. */
			if (t->tm_isdst < 0)
				break;
			long diff = t->tm_isdst == 0 ? -timezone : -altzone;
			put(o, diff < 0 ? "-" : "+", 1);
			if (diff < 0)
				diff = -diff;
			diff /= 60;
			num(o, (int)(diff / 60 * 100 + diff % 60), P_FOUR, pad);
			break;
		}
		case '+': format(o, "%a %b %e %H:%M:%S %Z %Y", t); break;
		case '-': if (pad) goto other; pad = 1; goto again;
		case '_': if (pad) goto other; pad = 2; goto again;
		case '0': if (pad) goto other; pad = 3; goto again;
		default:
		other:
			/* Anything else, and %%: the character itself. */
			put(o, f, 1);
			break;
		}
	}
}

API size_t strftime(char *restrict buf, size_t max, const char *restrict fmt, const struct tm *restrict tm)
{
	tzset();
	if (!max)
		return 0;
	struct out o = {buf, max, 0};
	format(&o, fmt, tm);
	*o.p = 0;
	if (o.full)
		return 0;
	return (size_t)(o.p - buf);
}

API size_t strftime_l(char *restrict buf, size_t max, const char *restrict fmt, const struct tm *restrict tm,
		      locale_t l)
{
	return strftime(buf, max, fmt, tm);
}
