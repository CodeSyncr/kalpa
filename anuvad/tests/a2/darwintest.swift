// darwintest.swift: the Darwin and ObjectiveC Swift overlays on Anuvad,
// without Foundation (phase A2 step 2, ADR-A007). Built on a Mac by
// build-on-mac.sh; every line it prints must match the Mac's output.

import Darwin
import ObjectiveC

let fd = open("/anuvad-no-such-file", O_RDONLY)
let err = errno
print("open missing file:", fd, "errno == ENOENT:", err == ENOENT, "POSIXErrorCode:", POSIXErrorCode(rawValue: err) == .ENOENT)
print("strerror:", String(cString: strerror(err)))
errno = EAGAIN
print("errno can be set:", errno == EAGAIN)

print("getpid > 0:", getpid() > 0, "getppid > 0:", getppid() > 0)

setenv("ANUVAD_TEST_VAR", "from swift", 1)
print("getenv:", String(cString: getenv("ANUVAD_TEST_VAR")))
unsetenv("ANUVAD_TEST_VAR")
print("getenv after unsetenv is nil:", getenv("ANUVAD_TEST_VAR") == nil)

var template = Array("/tmp/anuvad-darwin-XXXXXX".utf8CString)
let dir = template.withUnsafeMutableBufferPointer { String(cString: mkdtemp($0.baseAddress!)) }
let path = dir + "/file.txt"
let wfd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0o644)
let message = "written through the Darwin overlay\n"
let wrote = message.withCString { write(wfd, $0, strlen($0)) }
close(wfd)
var st = stat()
stat(path, &st)
print("file: wrote", wrote, "bytes, stat size =", st.st_size, "mode =", String(st.st_mode & 0o777, radix: 8), "regular =", (st.st_mode & S_IFMT) == S_IFREG)
if let f = fopen(path, "r") {
	var line = [CChar](repeating: 0, count: 128)
	fgets(&line, 128, f)
	fclose(f)
	print("fgets:", String(cString: line), terminator: "")
}
unlink(path)
rmdir(dir)
print("cleaned up:", access(dir, F_OK) == -1 && errno == ENOENT)

print("math: sqrt =", sqrt(2.0), "Float sqrt =", sqrt(Float(2)), "pow =", pow(2.0, 10.0), "cbrt =", cbrt(27.0))
print("math: sin(0) =", sin(0.0), "atan2 =", atan2(1.0, 1.0) * 4, "exp(1) =", exp(1.0), "log10 =", log10(1000.0))
let (lg, sign) = lgamma(-2.5)
let (ipart, fpart) = modf(3.75)
let (mant, ex) = frexp(48.0)
print("math tuples: lgamma =", lg, sign, "modf =", ipart, fpart, "frexp =", mant, ex)
print("math: ldexp =", ldexp(0.75, 6), "scalbn =", scalbn(1.5, 3), "remquo =", remquo(10.0, 3.0), "fma =", fma(2.0, 3.0, 4.0))
let quietNaN: Double = nan("")
print("math: nan is nan:", quietNaN.isNaN, "fmax =", fmax(1.0, .nan), "copysign =", copysign(3.0, -0.0))

var buf = [CChar](repeating: 0, count: 64)
let n = withVaList([Int32(42), 3.14159, Int(-7)]) { vsnprintf(&buf, 64, "%d %.3f %ld", $0) }
print("vsnprintf:", n, String(cString: buf))

var values: [Int32] = [5, 3, 9, 1, 7]
qsort(&values, values.count, MemoryLayout<Int32>.size) { a, b in
	let x = a!.load(as: Int32.self), y = b!.load(as: Int32.self)
	return x < y ? -1 : (x > y ? 1 : 0)
}
print("qsort with a Swift closure:", values)

var ts = timespec()
let clockOK = clock_gettime(CLOCK_MONOTONIC, &ts) == 0 && (ts.tv_sec > 0 || ts.tv_nsec > 0)
var tv = timeval()
gettimeofday(&tv, nil)
print("clock_gettime:", clockOK, "gettimeofday after 2020:", tv.tv_sec > 1_577_836_800)

final class ThreadBox { var value = 0 }
let box = ThreadBox()
var thread: pthread_t?
let rc = pthread_create(&thread, nil, { arg in
	let b = Unmanaged<ThreadBox>.fromOpaque(arg).takeUnretainedValue()
	b.value = 99
	return nil
}, Unmanaged.passUnretained(box).toOpaque())
pthread_join(thread!, nil)
print("pthread_create:", rc, "value set by the thread =", box.value)

var key = pthread_key_t()
pthread_key_create(&key, nil)
pthread_setspecific(key, UnsafeRawPointer(bitPattern: 0x1234))
var otherThread: pthread_t?
var seenElsewhere = 1
pthread_create(&otherThread, nil, { _ in
	seenElsewhere = pthread_getspecific(key) == nil ? 0 : 1
	return nil
}, nil)
pthread_join(otherThread!, nil)
print("pthread key: here =", pthread_getspecific(key) == UnsafeMutableRawPointer(bitPattern: 0x1234), "nil on another thread =", seenElsewhere == 0)

var mutex = pthread_mutex_t()
pthread_mutex_init(&mutex, nil)
print("mutex: trylock =", pthread_mutex_trylock(&mutex), "trylock again =", pthread_mutex_trylock(&mutex) == EBUSY ? "EBUSY" : "other", "unlock =", pthread_mutex_unlock(&mutex))
pthread_mutex_destroy(&mutex)

var caught: Int32 = 0
signal(SIGUSR2) { caught = $0 }
raise(SIGUSR2)
print("signal handler caught SIGUSR2:", caught == SIGUSR2)

let p = malloc(100)!
memset(p, 0x41, 99)
p.storeBytes(of: 0, toByteOffset: 99, as: UInt8.self)
print("malloc/memset:", strlen(p.assumingMemoryBound(to: CChar.self)), "malloc_size >= 100:", malloc_size(p) >= 100)
free(p)

print("DarwinBoolean:", DarwinBoolean(true).boolValue, "ObjCBool:", ObjCBool(false).boolValue)

let plain = NSObject()
print("NSObject: class name =", String(cString: object_getClassName(plain)), "responds to init:", plain.responds(to: sel_registerName("init")), "to missing:", plain.responds(to: sel_registerName("anuvadMissing")))
print("NSObject: isKind(of: NSObject) =", plain.isKind(of: NSObject.self), "isEqual itself =", plain.isEqual(plain), "isEqual another =", plain.isEqual(NSObject()), "hash stable =", plain.hash == plain.hash)
let sel = Selector(("anuvadTestSelector:"))
print("Selector: name =", String(cString: sel_getName(sel)), "same as registered =", sel == sel_registerName("anuvadTestSelector:"))

var deinits = 0
final class Tracked: NSObject {
	let onDeinit: () -> Void
	init(_ f: @escaping () -> Void) { onDeinit = f }
	deinit { onDeinit() }
}
autoreleasepool {
	for _ in 0..<10 { _ = Tracked { deinits += 1 } }
}
let tracked = Tracked {}
print("autoreleasepool: objects freed =", deinits, "Swift subclass name =", String(cString: class_getName(type(of: tracked))).hasSuffix("Tracked"), "superclass =", String(cString: class_getName(class_getSuperclass(type(of: tracked))!)))
var assocKey: UInt8 = 0
objc_setAssociatedObject(plain, &assocKey, tracked, .OBJC_ASSOCIATION_RETAIN)
print("associated object is the Tracked object:", objc_getAssociatedObject(plain, &assocKey) as AnyObject === tracked)
print("done")
