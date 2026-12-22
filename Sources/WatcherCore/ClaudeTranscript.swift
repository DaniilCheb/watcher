import Foundation

/// Reads only the git branch Claude notes on each transcript line. Never keeps messages.
struct ClaudeTranscriptReader {
    private struct Line: Decodable {
        let gitBranch: String?
        let isSidechain: Bool?
    }

    private struct Entry {
        let size: UInt64
        let modified: Date
        let branch: String?
    }

    // Almost every line has a branch, so this only bounds the odd transcript without one.
    private static let limit: UInt64 = 8 * 1024 * 1024
    private static let marker = Data(#""gitBranch""#.utf8)
    private var cache: [URL: Entry] = [:]

    /// The branch on the latest complete line, or the last one found if the file can't be read now.
    mutating func branch(in url: URL) -> String? {
        let known = cache[url]
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              let size = attributes[.size] as? UInt64, let modified = attributes[.modificationDate] as? Date
        else { return known?.branch }
        if let known, known.size == size, known.modified == modified { return known.branch }
        guard let file = try? FileHandle(forReadingFrom: url) else { return known?.branch }
        defer { try? file.close() }
        var branch: String?
        do {
            try file.readLinesBackwards(from: size, limit: Self.limit) { data in
                guard data.range(of: Self.marker) != nil,
                      let line = try? JSONDecoder().decode(Line.self, from: data),
                      line.isSidechain != true, let found = line.gitBranch else { return true }
                branch = found
                return false
            }
        } catch { return known?.branch }
        branch = branch ?? known?.branch
        cache[url] = Entry(size: size, modified: modified, branch: branch)
        return branch
    }

    /// Claude names a project's folder after its path, with a dash for everything but plain letters and digits.
    static func file(id: String, folder: String, home: URL) -> URL {
        let name = String(folder.utf16.map { unit -> Character in
            guard let scalar = Unicode.Scalar(unit), scalar.isASCII else { return "-" }
            let character = Character(scalar)
            return character.isLetter || character.isNumber ? character : "-"
        })
        return home.appending(path: ".claude/projects/\(name)/\(id).jsonl")
    }
}

extension FileHandle {
    /// Walk JSONL records backwards until `body` returns false. A record can span any number of blocks.
    /// Keep a split record as fragments to avoid repeatedly copying a long line.
    func readLinesBackwards(from size: UInt64, limit: UInt64 = .max, _ body: (Data) throws -> Bool) throws {
        var offset = size
        var fragments: [Data] = []
        while offset > 0, size - offset < limit {
            let count = min(offset, 64 * 1024)
            offset -= count
            try seek(toOffset: offset)
            guard let block = try read(upToCount: Int(count)), block.count == count else {
                throw CocoaError(.fileReadUnknown)
            }
            var end = block.endIndex
            while end > block.startIndex {
                let newline = block[..<end].lastIndex(of: 10)
                let start = newline.map { $0 + 1 } ?? block.startIndex
                if newline == nil && offset > 0 {
                    fragments.append(block[start..<end])
                    break
                }
                var line = block[start..<end]
                for fragment in fragments.reversed() { line.append(fragment) }
                fragments.removeAll(keepingCapacity: true)
                guard try body(line) else { return }
                end = newline ?? block.startIndex
            }
        }
    }
}
