// concurrencytest.swift: Swift Concurrency on Anuvad, without Foundation
// (phase A2 step 2, ADR-A007). Built on a Mac by build-on-mac.sh; every line
// it prints must match the Mac's output.

actor Counter {
	private var value = 0
	func add(_ n: Int) { value += n }
	func get() -> Int { value }
}

enum Boom: Error { case bang(Int) }

enum Context {
	@TaskLocal static var name = "none"
}

@MainActor var mainLog: [String] = []

func serialFib(_ n: Int) -> Int { n < 2 ? n : serialFib(n - 1) + serialFib(n - 2) }

func parallelFib(_ n: Int) async -> Int {
	if n < 15 { return serialFib(n) }
	async let a = parallelFib(n - 1)
	async let b = parallelFib(n - 2)
	return await a + b
}

func slowValue(_ v: Int, after ms: Int) async throws -> Int {
	try await Task.sleep(for: .milliseconds(ms))
	return v
}

struct Countdown: AsyncSequence {
	typealias Element = Int
	let from: Int
	struct AsyncIterator: AsyncIteratorProtocol {
		var n: Int
		mutating func next() async -> Int? {
			if n == 0 { return nil }
			await Task.yield()
			defer { n -= 1 }
			return n
		}
	}
	func makeAsyncIterator() -> AsyncIterator { AsyncIterator(n: from) }
}

@main
struct Main {
	static func main() async {
		print("async let: parallelFib(27) =", await parallelFib(27))

		let squares = await withTaskGroup(of: Int.self) { group in
			for i in 1...100 { group.addTask { i * i } }
			var sum = 0
			for await v in group { sum += v }
			return sum
		}
		print("task group: sum of squares 1...100 =", squares)

		let counter = Counter()
		await withTaskGroup(of: Void.self) { group in
			for _ in 0..<2000 { group.addTask { await counter.add(1) } }
		}
		print("actor: 2000 increments =", await counter.get())

		do {
			try await withThrowingTaskGroup(of: Int.self) { group in
				group.addTask { throw Boom.bang(7) }
				group.addTask { try await slowValue(1, after: 5000) }
				for try await _ in group {}
			}
			print("throwing group: no error")
		} catch Boom.bang(let n) {
			print("throwing group: caught bang", n, "and cancelled the slow child")
		} catch {
			print("throwing group: other error", error)
		}

		let resumed = await withCheckedContinuation { (k: CheckedContinuation<Int, Never>) in
			Task.detached { k.resume(returning: 42) }
		}
		print("checked continuation:", resumed)

		do {
			let _: Int = try await withUnsafeThrowingContinuation { k in
				k.resume(throwing: Boom.bang(3))
			}
		} catch Boom.bang(let n) {
			print("unsafe continuation threw bang", n)
		} catch {
			print("unsafe continuation: other error")
		}

		let stream = AsyncStream<Int> { c in
			Task {
				for i in 1...5 { c.yield(i * 10) }
				c.finish()
			}
		}
		var got: [Int] = []
		for await v in stream { got.append(v) }
		print("async stream:", got)

		let failing = AsyncThrowingStream<Int, Error> { c in
			c.yield(1)
			c.yield(2)
			c.finish(throwing: Boom.bang(9))
		}
		var seen: [Int] = []
		do {
			for try await v in failing { seen.append(v) }
		} catch {
			print("throwing stream: got", seen, "then", error)
		}

		let doubledOdds = Countdown(from: 9).filter { $0 % 2 == 1 }.map { $0 * 2 }
		var out: [Int] = []
		for await v in doubledOdds { out.append(v) }
		print("async sequence filter and map:", out)

		let clock = ContinuousClock()
		let start = clock.now
		try? await Task.sleep(for: .milliseconds(120))
		let slept = clock.now - start
		print("Task.sleep 120 ms: at least 120 ms =", slept >= .milliseconds(120), "under 5 s =", slept < .seconds(5))

		let suspending = SuspendingClock()
		let s0 = suspending.now
		try? await suspending.sleep(until: s0.advanced(by: .milliseconds(30)), tolerance: nil)
		print("SuspendingClock sleep 30 ms done:", suspending.now - s0 >= .milliseconds(30))

		let sleeper = Task { () -> String in
			do {
				try await Task.sleep(for: .seconds(30))
				return "finished sleeping"
			} catch is CancellationError {
				return "cancelled"
			} catch {
				return "other error"
			}
		}
		sleeper.cancel()
		print("cancelled sleeping task:", await sleeper.value)

		let checker = Task { () -> Bool in
			while !Task.isCancelled { await Task.yield() }
			return Task.isCancelled
		}
		try? await Task.sleep(for: .milliseconds(10))
		checker.cancel()
		print("Task.isCancelled seen:", await checker.value)

		await Context.$name.withValue("outer") {
			let inherited = await Task { Context.name }.value
			let detached = await Task.detached { Context.name }.value
			let nested = await Context.$name.withValue("inner") { Context.name }
			print("task local: inherited =", inherited, "detached =", detached, "nested =", nested, "after =", Context.name)
		}

		await MainActor.run { mainLog.append("first") }
		await Task { @MainActor in mainLog.append("second") }.value
		print("main actor log:", await MainActor.run { mainLog })

		// Awaiting a task raises its priority to the waiter's, so only the
		// highest one is certain.
		let high = await Task(priority: .high) { Task.currentPriority }.value
		print("priority: high =", high == .high)

		let thrown = Task { () throws -> Int in throw Boom.bang(5) }
		do {
			_ = try await thrown.value
		} catch {
			print("throwing task value:", error)
		}

		let many = await withTaskGroup(of: Int.self) { group in
			for i in 0..<10_000 { group.addTask { i % 7 } }
			return await group.reduce(0, +)
		}
		print("10000 child tasks: sum =", many)

		let order = Counter()
		let first = Task.detached { try? await Task.sleep(for: .milliseconds(80)); await order.add(1) }
		let second = Task.detached { await order.add(100) }
		await second.value
		let afterSecond = await order.get()
		await first.value
		print("detached tasks: after the quick one =", afterSecond, "after both =", await order.get())

		print("done")
	}
}
