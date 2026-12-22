import Foundation

/// Discovery only when Codex's current SQLite index is unavailable. The normal
/// log reader still determines turn status and usage from the live event stream.
struct CodexRollout {
    let id: String
    let folder: String?
    let url: URL

    private struct Header: Decodable {
        struct Metadata: Decodable {
            let id, source: String
            let cwd: String?
            let git: Git?
        }
        struct Git: Decodable {
            let branch: String?
        }
        let type: String
        let payload: Metadata
    }

    static func recent(in directory: URL, since cutoff: Date) -> [Self] {
        let keys: Set<URLResourceKey> = [.isRegularFileKey, .isSymbolicLinkKey, .contentModificationDateKey]
        guard let files = FileManager.default.enumerator(at: directory, includingPropertiesForKeys: Array(keys),
                                                         options: [.skipsHiddenFiles, .skipsPackageDescendants])
        else { return [] }
        // Sessions can resume months after their creation date. Filter by file
        // modification time, not the date in the directory name.
        var candidates: [(URL, Date)] = []
        for case let file as URL in files {
            guard file.pathExtension == "jsonl", file.lastPathComponent.hasPrefix("rollout-"),
                  let info = try? file.resourceValues(forKeys: keys), info.isRegularFile == true,
                  info.isSymbolicLink == false, let modified = info.contentModificationDate, modified >= cutoff
            else { continue }
            candidates.append((file, modified))
        }
        var seen = Set<String>()
        return candidates.sorted { $0.1 > $1.1 }.compactMap { file, _ in
            guard let header = try? header(in: file), header.type == "session_meta",
                  header.payload.source == "vscode", UUID(uuidString: header.payload.id) != nil,
                  file.lastPathComponent.hasSuffix("-\(header.payload.id).jsonl"),
                  seen.insert(header.payload.id).inserted else { return nil }
            return Self(id: header.payload.id, folder: header.payload.cwd, url: file)
        }
    }

    /// The branch the thread started on. Nil until the log's first line is complete.
    static func branch(in url: URL) -> String?? {
        guard let header = try? header(in: url) else { return nil }
        return .some(header.payload.git?.branch)
    }

    private static func header(in url: URL) throws -> Header? {
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        var data = Data()
        while data.count < 256 * 1024, let chunk = try file.read(upToCount: 8192), !chunk.isEmpty {
            if let end = chunk.firstIndex(of: 10) {
                data.append(chunk[..<end])
                return try JSONDecoder().decode(Header.self, from: data)
            }
            data.append(chunk)
        }
        return nil
    }
}
