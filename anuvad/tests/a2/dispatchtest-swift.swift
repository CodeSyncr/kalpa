// dispatchtest-swift.swift: libdispatch through its Swift API on Anuvad,
// without Foundation (phase A2 step 2, ADR-A007). Built on a Mac by
// build-on-mac.sh; every line it prints must match the Mac's output.

import Dispatch
import Darwin

func elapsedMs(since t: DispatchTime) -> UInt64 {
	(DispatchTime.now().uptimeNanoseconds - t.uptimeNanoseconds) / 1_000_000
}

let serial = DispatchQueue(label: "anuvad.serial")
var order: [Int] = []
for i in 0..<10 { serial.async { order.append(i) } }
serial.sync {}
print("serial queue order:", order)

let concurrent = DispatchQueue(label: "anuvad.concurrent", attributes: .concurrent)
var log: [String] = []
let logLock = DispatchQueue(label: "anuvad.log")
for _ in 0..<8 { concurrent.async { logLock.sync { log.append("r") } } }
concurrent.async(flags: .barrier) { logLock.sync { log.append("B") } }
for _ in 0..<8 { concurrent.async { logLock.sync { log.append("r") } } }
concurrent.sync(flags: .barrier) {}
let barrierAt = log.firstIndex(of: "B") ?? -1
print("barrier: position =", barrierAt, "of", log.count)

let group = DispatchGroup()
var total = 0
let totalLock = DispatchQueue(label: "anuvad.total")
for i in 1...50 {
	DispatchQueue.global().async(group: group) { totalLock.sync { total += i } }
}
group.enter()
DispatchQueue.global(qos: .utility).async { totalLock.sync { total += 1000 }; group.leave() }
print("group wait:", group.wait(timeout: .now() + .seconds(10)) == .success ? "success" : "timed out", "total =", totalLock.sync { total })

let notified = DispatchSemaphore(value: 0)
let g2 = DispatchGroup()
DispatchQueue.global().async(group: g2) { usleep(20_000) }
g2.notify(queue: .global()) { notified.signal() }
print("group notify:", notified.wait(timeout: .now() + .seconds(10)) == .success ? "ran" : "timed out")

let sem = DispatchSemaphore(value: 2)
var inside = 0
var maxInside = 0
let insideLock = DispatchQueue(label: "anuvad.inside")
DispatchQueue.concurrentPerform(iterations: 16) { _ in
	sem.wait()
	insideLock.sync { inside += 1; maxInside = max(maxInside, inside) }
	usleep(2000)
	insideLock.sync { inside -= 1 }
	sem.signal()
}
print("semaphore(2): most inside at once <= 2:", maxInside <= 2, "and at least 1:", maxInside >= 1)

var perform = [Int](repeating: 0, count: 64)
perform.withUnsafeMutableBufferPointer { buf in
	DispatchQueue.concurrentPerform(iterations: buf.count) { i in buf[i] = i * 3 }
}
print("concurrentPerform: sum =", perform.reduce(0, +))

let afterStart = DispatchTime.now()
let afterDone = DispatchSemaphore(value: 0)
DispatchQueue.global().asyncAfter(deadline: .now() + .milliseconds(100)) { afterDone.signal() }
afterDone.wait()
let afterMs = elapsedMs(since: afterStart)
print("asyncAfter 100 ms: at least 100 ms =", afterMs >= 100, "under 5 s =", afterMs < 5000)

let wallStart = DispatchWallTime.now()
let wallDone = DispatchSemaphore(value: 0)
DispatchQueue.global().asyncAfter(wallDeadline: wallStart + .milliseconds(50)) { wallDone.signal() }
print("asyncAfter wall deadline:", wallDone.wait(wallTimeout: wallStart + .seconds(10)) == .success ? "ran" : "timed out")

var itemRan = false
let item = DispatchWorkItem { itemRan = true }
item.cancel()
serial.async(execute: item)
serial.sync {}
print("cancelled work item ran:", itemRan, "isCancelled =", item.isCancelled)

let notifyDone = DispatchSemaphore(value: 0)
var steps: [String] = []
let work = DispatchWorkItem { steps.append("work") }
work.notify(queue: serial) { steps.append("notify"); notifyDone.signal() }
serial.async(execute: work)
notifyDone.wait()
print("work item notify:", serial.sync { steps })

let key = DispatchSpecificKey<String>()
let tagged = DispatchQueue(label: "anuvad.tagged")
tagged.setSpecific(key: key, value: "tagged")
print("queue specific: on queue =", tagged.sync { DispatchQueue.getSpecific(key: key) ?? "nil" }, "elsewhere =", DispatchQueue.getSpecific(key: key) ?? "nil")
tagged.sync { dispatchPrecondition(condition: .onQueue(tagged)) }
dispatchPrecondition(condition: .notOnQueue(tagged))
print("dispatchPrecondition passed")
print("queue label:", tagged.label, "qos of a utility queue:", DispatchQueue(label: "q", qos: .utility).qos.qosClass == .utility)

let timer = DispatchSource.makeTimerSource(queue: serial)
var ticks = 0
let timerDone = DispatchSemaphore(value: 0)
timer.schedule(deadline: .now() + .milliseconds(10), repeating: .milliseconds(10))
timer.setEventHandler {
	ticks += 1
	if ticks == 5 { timer.cancel() }
}
timer.setCancelHandler { timerDone.signal() }
timer.resume()
print("timer source:", timerDone.wait(timeout: .now() + .seconds(10)) == .success ? "cancelled" : "timed out", "after", serial.sync { ticks }, "ticks")

signal(SIGUSR1, SIG_IGN)
let sigSource = DispatchSource.makeSignalSource(signal: SIGUSR1, queue: serial)
let sigDone = DispatchSemaphore(value: 0)
var sigCount = 0
sigSource.setEventHandler {
	sigCount += Int(sigSource.data)
	if sigCount >= 2 { sigDone.signal() }
}
sigSource.resume()
serial.sync {}
kill(getpid(), SIGUSR1)
usleep(50_000)
kill(getpid(), SIGUSR1)
print("signal source:", sigDone.wait(timeout: .now() + .seconds(10)) == .success ? "saw 2 signals" : "timed out")
sigSource.cancel()

let pipeEnds = UnsafeMutablePointer<Int32>.allocate(capacity: 2)
pipe(pipeEnds)
let readSource = DispatchSource.makeReadSource(fileDescriptor: pipeEnds[0], queue: serial)
let readDone = DispatchSemaphore(value: 0)
var readText = ""
readSource.setEventHandler {
	var buf = [UInt8](repeating: 0, count: 64)
	let n = read(pipeEnds[0], &buf, 64)
	if n > 0 { readText += String(decoding: buf[0..<n], as: UTF8.self) }
	if readText.hasSuffix("!") { readSource.cancel(); readDone.signal() }
}
readSource.resume()
_ = "hello, pipe!".withCString { write(pipeEnds[1], $0, 12) }
print("read source:", readDone.wait(timeout: .now() + .seconds(10)) == .success ? readText : "timed out")

var data = DispatchData.empty
"abc".utf8.withContiguousStorageIfAvailable { data.append(UnsafeRawBufferPointer($0)) }
"defgh".utf8.withContiguousStorageIfAvailable { data.append(UnsafeRawBufferPointer($0)) }
let bytes = [UInt8](data)
print("DispatchData: count =", data.count, "text =", String(decoding: bytes, as: UTF8.self), "slice =", String(decoding: [UInt8](data.subdata(in: 2..<6)), as: UTF8.self))

let mainRan = DispatchSemaphore(value: 0)
DispatchQueue.global().async {
	DispatchQueue.main.async {
		print("main queue: ran on the main thread =", pthread_main_np() == 1)
		DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(20)) {
			print("done")
			exit(0)
		}
	}
	mainRan.signal()
}
mainRan.wait()
dispatchMain()
