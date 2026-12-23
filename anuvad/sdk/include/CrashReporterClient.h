/*
 * Anuvad's CrashReporterClient.h (ADR-A004). A Mac's crash reporter reads
 * a message a library leaves before it stops the program. Kalpa has no
 * crash reporter; the libraries that use this also print the message, so
 * here it is only kept, per source file.
 */
#ifndef _ANUVAD_CRASHREPORTERCLIENT_H
#define _ANUVAD_CRASHREPORTERCLIENT_H

static const char *__anuvad_crash_message;
static inline const char *CRGetCrashLogMessage(void) { return __anuvad_crash_message; }
static inline void CRSetCrashLogMessage(const char *m) { __anuvad_crash_message = m; }
static inline const char *CRGetCrashLogMessage2(void) { return 0; }
static inline void CRSetCrashLogMessage2(const char *m) { (void)m; }

#endif
