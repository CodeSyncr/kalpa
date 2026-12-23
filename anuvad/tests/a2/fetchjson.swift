// fetchjson: the A2 gate's Swift tool (ANUVAD.md). It fetches a JSON list
// over HTTP with URLSession and decodes it with JSONDecoder.
import Foundation

struct Repo: Decodable {
    let name: String
    let stars: Int
    let tags: [String]
    let updated: Date
}

@main
struct FetchJSON {
    static func main() async throws {
        let arg = CommandLine.arguments.dropFirst().first ?? "http://127.0.0.1:8080/repos.json"
        guard let url = URL(string: arg) else { fatalError("not a URL: \(arg)") }
        let (data, response) = try await URLSession.shared.data(from: url)
        guard let http = response as? HTTPURLResponse else { fatalError("not HTTP") }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        let repos = try decoder.decode([Repo].self, from: data)
        print("HTTP \(http.statusCode), \(http.value(forHTTPHeaderField: "Content-Type") ?? "?"), \(data.count) bytes, \(repos.count) repos")
        for r in repos.sorted(by: { $0.stars > $1.stars }) {
            let day = r.updated.formatted(.iso8601.year().month().day())
            print("\(r.name): \(r.stars) stars, updated \(day), tags \(r.tags.joined(separator: ", "))")
        }
    }
}
