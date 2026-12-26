/* The C side of Swift's Darwin module when Anuvad builds the Mac's Swift
 * overlays (overlays.sh, ADR-A007): the public C, POSIX, BSD and Mach
 * headers of the Anuvad SDK. Anuvad's own list, not a copy of the macOS
 * SDK's module map; what matters is that the overlays' Swift sources see the
 * declarations they extend. Everything here is textual, as Swift's Glibc
 * module is on Linux: C types mangle the same whichever module they're in.
 * Not yet: what needs Libinfo's headers (pwd.h, grp.h, netdb.h; util.h). */
#include <TargetConditionals.h>
#include <Availability.h>
#include <AvailabilityMacros.h>
#include <MacTypes.h>

#include <sys/types.h>
#include <sys/cdefs.h>
#include <stddef.h>
#include <stdint.h>
#include <stdarg.h>
#include <stdbool.h>

#include <assert.h>
#include <ctype.h>
#include <errno.h>
#include <fenv.h>
#include <float.h>
#include <inttypes.h>
#include <iso646.h>
#include <limits.h>
#include <locale.h>
#include <math.h>
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <wchar.h>
#include <wctype.h>

#include <aio.h>
#include <alloca.h>
#include <copyfile.h>
#include <crt_externs.h>
#include <dirent.h>
#include <dlfcn.h>
#include <err.h>
#include <execinfo.h>
#include <fcntl.h>
#include <fnmatch.h>
#include <fts.h>
#include <ftw.h>
#include <getopt.h>
#include <glob.h>
#include <langinfo.h>
#include <libgen.h>
#include <monetary.h>
#include <nl_types.h>
#include <paths.h>
#include <poll.h>
#include <pthread.h>
#include <regex.h>
#include <sched.h>
#include <search.h>
#include <semaphore.h>
#include <spawn.h>
#include <strings.h>
#include <sysexits.h>
#include <syslog.h>
#include <termios.h>
#include <ulimit.h>
#include <unistd.h>
#include <utime.h>
#include <utmpx.h>
#include <vis.h>
#include <wordexp.h>
#include <xlocale.h>
#include <malloc/malloc.h>

#include <sys/attr.h>
#include <sys/event.h>
#include <sys/file.h>
#include <sys/ioctl.h>
#include <sys/ipc.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/param.h>
#include <sys/proc.h>
#include <sys/resource.h>
#include <sys/select.h>
#include <sys/sem.h>
#include <sys/shm.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <sys/sysctl.h>
#include <sys/time.h>
#include <sys/times.h>
#include <sys/ttycom.h>
#include <sys/uio.h>
#include <sys/un.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <sys/xattr.h>

#include <net/if.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <arpa/inet.h>

#include <mach/mach.h>
#include <mach/mach_error.h>
#include <mach/mach_time.h>
#include <mach-o/dyld.h>
#include <mach-o/loader.h>

#include <os/lock.h>
