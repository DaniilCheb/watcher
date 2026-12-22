import Foundation
import SQLite3

/// Reads current sessions from local files and databases. Read-only.
public actor RecentSessions {
    private struct ClaudeDetail {
        var title, summary, folder: String?
        /// Where Claude works now: a worktree, or the same as `folder`.
        var workingFolder: String?
        var archived, asksUser: Bool
        var lastActivity: Date?
        /// Set when the latest message ended in an error: `.limit` for a usage limit, otherwise `.error`.
        var stopped: Reason?

        func finishedState(now: Date) -> SessionState {
            switch stopped {
            case .limit(let resets?) where resets <= now: .needsYou(.limit(resets: nil))
            case let reason?: .needsYou(reason)
            case nil: asksUser ? .needsYou(.reply) : .ready(stoppedEarly: false)
            }
        }
    }

    /// The live Claude file goes away when its process exits. Keep just enough
    /// information to look up the original review until it's archived or deleted.
    private struct ClaudeReview: Codable, Equatable {
        let host: String
        let since: Date
    }

    private let reviewFile: URL?
    private var reviews: [String: ClaudeReview] = [:]
    private var savedReviews: [String: ClaudeReview] = [:]
    private let home: URL
    private let finishedLimit: Int?
    private var detailCache: [URL: (modified: Date, detail: ClaudeDetail)] = [:]
    private var logReader = CodexLogReader()
    private var transcripts = ClaudeTranscriptReader()
    private var codexBranches: [URL: String?] = [:]
    private var warnings = Set<SessionWarning>()
    private var sawClaude = false
    private var sawLocal = false
    private var sawCloud = false
    private var sawCloudSettings = false
    private var seenCatalogs = Set<AgentApp>()
    private var codexUsage: CodexUsage?
    private var claudeLimitedUntil: Date?
    private var claudeFigures: (modified: Date, usage: ClaudeUsage)?

    /// A limit is useful for previews only. Live reviews stay visible until dismissed.
    public init(home: URL = FileManager.default.homeDirectoryForCurrentUser, finishedLimit: Int? = nil,
                reviewFile: URL? = nil) {
        self.reviewFile = reviewFile
        if let file = reviewFile, let data = try? Data(contentsOf: file),
           let saved = try? JSONDecoder().decode([String: ClaudeReview].self, from: data) {
            reviews = saved
            savedReviews = saved
        }
        self.home = home
        self.finishedLimit = finishedLimit
    }

    public func rows(now: Date = .now) -> [Row] { snapshot(now: now).rows }

    public func snapshot(now: Date = .now) -> SessionSnapshot {
        warnings.removeAll()
        var ids = Set<SessionKey>()
        let sources = [claudeRows(now: now), codexRows(now: now), codexCloudRows(now: now),
                       cursorRows(now: now), antigravityRows(now: now)]
        let rows = sources.flatMap { rows -> [Row] in
            let unique = rows.filter { ids.insert($0.id).inserted }
            guard let finishedLimit else { return unique }
            let finished = unique.filter(\.canBeDone).sorted { $0.since > $1.since }
            return unique.filter { !$0.canBeDone } + finished.prefix(max(0, finishedLimit))
        }
        if rows.isEmpty && !sawClaude && !sawLocal && !sawCloud && seenCatalogs.isEmpty && warnings.isEmpty {
            warnings.insert(.missing)
        }
        if rows.contains(where: { $0.state == .unknown }) { warnings.insert(.unknown) }
        let figures = claudeUsageFile()
        var claude = figures ?? ClaudeUsage(limitedUntil: nil)
        claude.limitedUntil = claudeLimitedUntil
        let usage = Usage(codex: codexUsage?.current(now: now),
                          claude: sawClaude || figures != nil ? claude.current(now: now) : nil)
        return SessionSnapshot(rows: rows, warnings: SessionWarning.allCases.filter { warnings.contains($0) }, usage: usage)
    }

    // MARK: Claude

    private func claudeRows(now: Date) -> [Row] {
        let dir = home.appending(path: ".claude/sessions")
        let available = exists(dir, warning: .claude)
        if available { sawClaude = true }
        else if sawClaude { warnings.insert(.claude) }
        guard available || !reviews.isEmpty else { return [] }
        let details = claudeDetailFiles()
        claudeLimitedUntil = claudeLimit(in: Array(details.values), now: now)
        let liveFiles = available ? contents(dir, warning: .claude) : []
        var rows: [Row] = liveFiles.filter { $0.pathExtension == "json" }.compactMap { file in
            guard let live = json(file), let source = live["entrypoint"] as? String else {
                warnings.insert(.claude)
                return nil
            }
            guard source == "claude-desktop" else { return nil }
            guard let id = live["sessionId"] as? String, !id.isEmpty,
                  let pid = live["pid"] as? Int32, pid > 0 else {
                warnings.insert(.claude)
                return nil
            }
            guard kill(pid, 0) == 0 || errno == EPERM else { return nil }
            let host = live["hostSessionId"] as? String
            let detail = host.flatMap { details[$0] }.flatMap(claudeDetail)
            reviews[id] = nil
            if detail?.archived == true { return nil }

            var since = date(live["statusUpdatedAt"]) ?? modificationDate(file) ?? .distantPast
            let state: SessionState
            switch live["status"] as? String {
            case "busy": state = .running
            case "waiting":
                state = .needsYou(live["waitingFor"] as? String == "input needed" ? .question : .permission(tool: nil))
            case "idle":
                // A turn that ends with a question is saved as idle too.
                state = detail?.finishedState(now: now) ?? .ready(stoppedEarly: false)
                // Reopening the app also updates the saved status, so the last activity is the better time.
                since = detail?.lastActivity ?? since
                if let host, detail != nil { reviews[id] = ClaudeReview(host: host, since: since) }
            default: state = .unknown
            }
            let key = SessionKey(app: .claude, id: id)
            let folder = detail?.folder ?? live["cwd"] as? String
            return Row(id: key, title: title(detail?.title ?? live["name"] as? String, folder: folder),
                       project: project(folder), branch: claudeBranch(id, folders: [live["cwd"] as? String, detail?.workingFolder]),
                       state: state, summary: detail?.summary.map { oneLine($0, limit: 200) },
                       since: since, link: sessionLink(for: key, hostSessionID: host))
        }
        let live = Set(rows.map(\.id.id))
        for (id, review) in reviews where !live.contains(id) {
            guard let file = details[review.host] else {
                if !warnings.contains(.claude) { reviews[id] = nil }
                continue
            }
            guard let detail = claudeDetail(file) else { continue }
            if detail.archived { reviews[id] = nil; continue }
            let key = SessionKey(app: .claude, id: id)
            rows.append(Row(id: key, title: title(detail.title, folder: detail.folder), project: project(detail.folder),
                            branch: claudeBranch(id, folders: [detail.workingFolder]),
                            state: detail.finishedState(now: now), summary: detail.summary.map { oneLine($0, limit: 200) },
                            since: review.since, link: sessionLink(for: key, hostSessionID: review.host)))
        }
        if let reviewFile, reviews != savedReviews {
            do {
                try FileManager.default.createDirectory(at: reviewFile.deletingLastPathComponent(), withIntermediateDirectories: true)
                try JSONEncoder().encode(reviews).write(to: reviewFile, options: .atomic)
                savedReviews = reviews
            } catch { warnings.insert(.saved) }
        }
        return rows
    }

    private func claudeBranch(_ id: String, folders: [String?]) -> String? {
        for case let folder? in folders {
            let file = ClaudeTranscriptReader.file(id: id, folder: folder, home: home)
            if let branch = transcripts.branch(in: file) { return sideBranch(branch) }
        }
        return nil
    }

    /// The latest reset among limits still running. A limit resets within a week,
    /// so older files are skipped without being read.
    private func claudeLimit(in files: [URL], now: Date) -> Date? {
        files.compactMap { file -> Date? in
            guard let modified = modificationDate(file), now.timeIntervalSince(modified) < 7 * 86400,
                  case .limit(let resets?)? = claudeDetail(file)?.stopped, resets > now else { return nil }
            return resets
        }.max()
    }

    /// The figures the Watcher mod for Claude saves each time Claude's usage moves.
    /// Read again only when the file changes.
    private func claudeUsageFile() -> ClaudeUsage? {
        let file = home.appending(path: "Library/Application Support/Watcher/claude-usage.json")
        guard let modified = modificationDate(file) else { claudeFigures = nil; return nil }
        if let cached = claudeFigures, cached.modified == modified { return cached.usage }
        guard let saved = json(file), let windows = saved["windows"] as? [[String: Any]] else { return claudeFigures?.usage }
        var usage = ClaudeUsage(limitedUntil: nil)
        for window in windows {
            guard let percent = (window["percentUsed"] as? NSNumber)?.doubleValue else { continue }
            let resets = (window["resetsAt"] as? String).flatMap(isoDate)
            switch window["kind"] as? String {
            case "five_hour": usage.fiveHour = UsageWindow(usedPercent: percent, minutes: 300, resetsAt: resets)
            case "seven_day": usage.weekly = UsageWindow(usedPercent: percent, minutes: 10080, resetsAt: resets)
            default: continue
            }
        }
        claudeFigures = (modified, usage)
        return usage
    }

    private func isoDate(_ text: String) -> Date? {
        let withFraction = ISO8601DateFormatter()
        withFraction.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return withFraction.date(from: text) ?? ISO8601DateFormatter().date(from: text)
    }

    private func claudeDetailFiles() -> [String: URL] {
        let root = home.appending(path: "Library/Application Support/Claude/claude-code-sessions")
        guard exists(root, warning: .claude) else { return [:] }
        var failed = false
        guard let all = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil, errorHandler: { _, _ in
            failed = true
            return true
        }) else { warnings.insert(.claude); return [:] }
        var found: [String: URL] = [:]
        for case let file as URL in all where file.pathExtension == "json" && file.lastPathComponent.hasPrefix("local_") {
            found[file.deletingPathExtension().lastPathComponent] = file
        }
        if failed { warnings.insert(.claude) }
        return found
    }

    private func claudeDetail(_ file: URL) -> ClaudeDetail? {
        let modified = modificationDate(file) ?? .distantPast
        if let cached = detailCache[file], cached.modified == modified { return cached.detail }
        guard let saved = json(file) else { warnings.insert(.claude); return detailCache[file]?.detail }
        let postTurn = saved["postTurnSummary"] as? [String: Any]
        let summary = (saved["turnWrapUp"] as? [String: Any])?["description"] as? String
            ?? postTurn?["status_detail"] as? String
        // The summary is written after the turn ends, so it can still describe an earlier message.
        let messageID = saved["lastAssistantUuid"] as? String
        let asksUser = postTurn?["asks_user"] as? Bool == true
            && messageID?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            && saved["postTurnSummaryFor"] as? String == messageID
        // The error is kept with the messages it belongs to. Once a later message exists, it's old.
        let errorRows = (saved["errorRows"] as? [String: Any])?["uuids"] as? [String] ?? []
        let failed = (saved["error"] as? String)?.isEmpty == false && messageID.map(errorRows.contains) == true
        let planLimit = (saved["priorErrorMark"] as? [String: Any])?["planLimit"] as? [String: Any]
        let stopped: Reason? = !failed ? nil : planLimit.map { .limit(resets: date($0["resetsAt"])) } ?? .error
        let detail = ClaudeDetail(title: saved["title"] as? String, summary: summary,
                                  folder: saved["originCwd"] as? String ?? saved["cwd"] as? String,
                                  workingFolder: saved["cwd"] as? String,
                                  archived: saved["isArchived"] as? Bool ?? false, asksUser: asksUser,
                                  lastActivity: date(saved["lastActivityAt"]), stopped: stopped)
        detailCache[file] = (modified, detail)
        return detail
    }

    // MARK: Codex

    private struct Thread {
        let id: String
        let name, folder, path, branch: String?
    }

    /// Try the newest compatible schema first. Old databases can remain after an upgrade.
    private func localThreads(now: Date) -> [Thread] {
        let root = home.appending(path: ".codex")
        let files = contents(root, warning: .codex)
        let candidates = files.compactMap { url -> (Int, URL)? in
            if url.lastPathComponent == "state.sqlite" { return (0, url) }
            guard let match = url.lastPathComponent.wholeMatch(of: /state_([0-9]+)\.sqlite/),
                  let version = Int(match.1) else { return nil }
            return (version, url)
        }.sorted { $0.0 > $1.0 }
        if candidates.isEmpty && (sawLocal || files.contains { $0.lastPathComponent == "sessions" }) {
            warnings.insert(.codex)
        }
        var catalog: [Thread] = []
        for (index, candidate) in candidates.enumerated() {
            let url = candidate.1
            do {
                let columns = try columns(url, table: "threads")
                guard columns.isSuperset(of: ["id", "rollout_path", "source", "archived"]) else {
                    warnings.insert(.codex)
                    continue
                }
                let optional = ["name", "title", "cwd", "git_branch"].map { columns.contains($0) ? $0 : "NULL" }
                var threads: [Thread] = []
                try query(url, """
                    SELECT id, rollout_path, \(optional.joined(separator: ", "))
                    FROM threads WHERE source = 'vscode' AND archived = 0
                    """) { statement in
                    guard let id = text(statement, 0), !id.isEmpty else { warnings.insert(.codex); return }
                    let name = text(statement, 2).flatMap { $0.isEmpty ? nil : $0 } ?? text(statement, 3)
                    threads.append(Thread(id: id, name: name, folder: text(statement, 4), path: text(statement, 1),
                                          branch: text(statement, 5)))
                }
                sawLocal = true
                if index == 0 { return threads }
                catalog = threads
                break
            } catch { warnings.insert(.codex) }
        }
        // An older database can still provide titles, but misses work started since
        // the upgrade. Prefer live rollouts with matching desktop session metadata.
        guard warnings.contains(.codex) else { return [] }
        let recent = CodexRollout.recent(in: root.appending(path: "sessions"), since: now - Self.recentWindow)
        guard !recent.isEmpty else { return catalog }
        sawLocal = true
        warnings.remove(.codex)
        warnings.insert(.codexFallback)
        let names = Dictionary(catalog.compactMap { thread in
            thread.name.map { (thread.id, $0) }
        }, uniquingKeysWith: { first, _ in first })
        let ids = Set(recent.map(\.id))
        return recent.map { Thread(id: $0.id, name: names[$0.id], folder: $0.folder, path: $0.url.path, branch: nil) }
            + catalog.filter { !ids.contains($0.id) }
    }

    private func codexRows(now: Date) -> [Row] {
        let threads = localThreads(now: now)
        let imported = importedThreads()
        var logs = Set<URL>()
        var rows: [Row] = []
        var usage: CodexUsage?
        defer { codexUsage = usage }
        // Finish the SQLite read before touching any log files.
        for thread in threads where !imported.contains(thread.id) {
            guard let path = thread.path, path.hasPrefix("/") else { warnings.insert(.codexLog); continue }
            let log = URL(filePath: path)
            logs.insert(log)
            let since: Date
            let state: SessionState
            var summary: String?
            do {
                let (turn, modified) = try logReader.lastTurn(in: log)
                // Usage is per account, so the most recently recorded figure wins.
                if let found = logReader.usage(in: log), found.recordedAt > usage?.recordedAt ?? .distantPast {
                    usage = found
                }
                switch turn {
                case .started(let at):
                    since = at
                    state = now.timeIntervalSince(modified) < 30 * 60 ? .running : .unknown
                case .completed(let at, let message):
                    (since, summary) = (at, message)
                    state = .ready(stoppedEarly: false)
                case .aborted(let at):
                    since = at
                    state = .ready(stoppedEarly: true)
                case nil:
                    warnings.insert(.codexLog)
                    continue
                }
            } catch {
                warnings.insert(.codexLog)
                continue
            }
            let key = SessionKey(app: .codex, id: thread.id)
            rows.append(Row(id: key, title: title(thread.name, folder: thread.folder), project: project(thread.folder),
                            branch: sideBranch(thread.branch ?? codexBranch(in: log)),
                            state: state, summary: summary, since: since, link: sessionLink(for: key, hostSessionID: nil)))
        }
        if rows.isEmpty, warnings.remove(.codexFallback) != nil { warnings.insert(.codex) }
        logReader.retain(logs)
        codexBranches = codexBranches.filter { logs.contains($0.key) }
        return rows
    }

    /// Codex notes the branch once, on the log's first line, so a log is read for it once.
    private func codexBranch(in log: URL) -> String? {
        if let known = codexBranches[log] { return known }
        guard let found = CodexRollout.branch(in: log) else { return nil }
        codexBranches[log] = .some(found)
        return found
    }

    /// Codex chats without a local folder. They run in the cloud, so only Codex's own catalog lists them.
    /// Ordinary ChatGPT chats are in the same catalog and are left out.
    private func codexCloudRows(now: Date) -> [Row] {
        let catalog = ".codex/sqlite/codex.db"
        // Codex saves an entry that lasts four hours when a turn starts, and leaves it there afterwards.
        // Only the chat and the time are read, since the entry also holds a private token.
        let lifetime: TimeInterval = 4 * 3600
        var turns: [String: Date] = [:]
        let settingsReadable = read(".codex/.codex-global-state.sqlite", """
            SELECT json_extract(entry.key, '$[1]'), json_extract(entry.value, '$.expiresAtMs')
            FROM settings, json_each(settings.value) AS entry
            WHERE settings.key = 'chatgpt-conversation-resume-tokens-v1'
            """) { query in
            let expires = Date(timeIntervalSince1970: sqlite3_column_double(query, 1) / 1000)
            guard let id = text(query, 0), expires > now else { return }
            turns[id] = max(turns[id] ?? .distantPast, expires - lifetime)
        }
        if settingsReadable { sawCloudSettings = true }
        else if sawCloudSettings { warnings.insert(.cloud) }
        // Codex also notes working chats when it quits, but can leave old notes behind.
        var active: [String: Date] = [:]
        read(catalog, "SELECT thread_id, observed_at_ms FROM active_chat_turns") { query in
            let seen = Date(timeIntervalSince1970: sqlite3_column_double(query, 1) / 1000)
            if let id = text(query, 0), now.timeIntervalSince(seen) < 2 * 3600 { active[id] = seen }
        }
        func row(_ id: String, _ name: String?, _ state: SessionState, since: Date) -> Row {
            Row(id: SessionKey(app: .codex, id: id), title: title(name, folder: nil), project: "No repo",
                state: state, since: since, link: codexCloudLink(id))
        }
        var rows: [Row] = []
        var listed: Set<String> = []
        let activityIncomplete = warnings.contains(.cloud)
        let fields = try? columns(home.appending(path: catalog), table: "local_thread_catalog")
        let displayTitle = fields?.contains("display_title") == true ? "display_title" : "NULL"
        // No limit here: a chat that just started again is still listed under its previous turn's time.
        let readable = read(catalog, """
            SELECT thread_id, \(displayTitle), source_updated_at,
              source_kind = 'chatgpt' AND conversation_origin = 'tpp' AND missing_candidate = 0
            FROM local_thread_catalog
            """) { query in
            guard let id = text(query, 0) else { return }
            listed.insert(id)
            guard sqlite3_column_int(query, 3) == 1 else { return }
            guard [SQLITE_INTEGER, SQLITE_FLOAT].contains(sqlite3_column_type(query, 2)) else {
                warnings.insert(.cloud)
                return
            }
            let saved = Date(timeIntervalSince1970: sqlite3_column_double(query, 2))
            // The chat is saved again when the turn ends.
            let started = turns[id].flatMap { $0 > saved ? $0 : nil } ?? active.first { $0.key.hasSuffix(id) }?.value
            let idle: SessionState = activityIncomplete ? .unknown : .ready(stoppedEarly: false)
            rows.append(row(id, text(query, 1), started == nil ? idle : .running, since: started ?? saved))
        }
        // Codex lists a new chat, with its title, only when its first turn ends.
        // An empty list means it couldn't be read, so nothing can be called new.
        if readable { sawCloud = true }
        else if sawCloud || !turns.isEmpty { warnings.insert(.cloud) }
        if readable && !listed.isEmpty {
            for (id, started) in turns where !listed.contains(id) {
                rows.append(row(id, "New Codex chat", .running, since: started))
            }
        }
        return rows
    }

    // MARK: Cursor and Google Antigravity

    // Both catalogs can keep years of history, including abandoned approval requests.
    private static let recentWindow: TimeInterval = 7 * 24 * 3600

    private func catalog(_ app: AgentApp, path: String, warning: SessionWarning,
                         load: (URL) throws -> [Row]) -> [Row] {
        let file = home.appending(path: path)
        guard exists(file, warning: warning) else {
            if seenCatalogs.contains(app) { warnings.insert(warning) }
            return []
        }
        do {
            let rows = try load(file)
            seenCatalogs.insert(app)
            return rows
        } catch {
            warnings.insert(warning)
            return []
        }
    }

    private func columns(_ file: URL, table: String) throws -> Set<String> {
        var names = Set<String>()
        try query(file, "PRAGMA table_info(\(table))") {
            if let name = text($0, 1) { names.insert(name) }
        }
        return names
    }

    private func cursorRows(now: Date) -> [Row] {
        catalog(.cursor, path: "Library/Application Support/Cursor/User/globalStorage/state.vscdb",
                warning: .cursor) { file in
            let cutoff = Int64((now.timeIntervalSince1970 - Self.recentWindow) * 1000)
            let headers = try columns(file, table: "composerHeaders")
            guard headers.contains("value") else { throw CocoaError(.fileReadCorruptFile) }
            // Only interpolate known field names. Cursor duplicates some of these
            // fields in the header JSON. Keep the fast column path when possible.
            func field(_ name: String, _ alternate: String) -> String {
                if headers.contains(name) { return "h.\(name)" }
                if headers.contains(alternate) { return "h.\(alternate)" }
                return "CASE WHEN json_valid(h.value) THEN json_extract(h.value, '$.\(name)') END"
            }
            let composer = field("composerId", "composer_id")
            let updated = field("lastUpdatedAt", "last_updated_at")
            let created = field("createdAt", "created_at")
            let archived = field("isArchived", "is_archived")
            let child = field("isSubagent", "is_subagent")
            // Use the small header table first. Look up only recent composer statuses by key.
            let hasDetails = try columns(file, table: "cursorDiskKV").isSuperset(of: ["key", "value"])
            let status = hasDetails ? """
                (SELECT CASE WHEN json_valid(d.value) THEN json_extract(d.value, '$.status') END
                 FROM cursorDiskKV d WHERE d.key = 'composerData:' || (\(composer)))
                """ : "NULL"
            var rows: [Row] = []
            try query(file, """
                SELECT \(composer), coalesce(\(updated), \(created)) AS activityTime, h.value, \(status),
                       \(archived), \(child)
                FROM composerHeaders h
                WHERE (\(archived)) IS NOT 1 AND (\(child)) IS NOT 1
                  AND (activityTime >= \(cutoff) OR activityTime IS NULL)
                """) { q in
                // Missing filters are not proof that this is a visible parent.
                guard text(q, 4) == "0", text(q, 5) == "0",
                      [SQLITE_INTEGER, SQLITE_FLOAT].contains(sqlite3_column_type(q, 1)),
                      let id = text(q, 0), !id.isEmpty, let raw = text(q, 2),
                      let header = try? JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any]
                else { warnings.insert(.cursor); return }
                guard header["isArchived"] as? Bool != true, header["isSubagent"] as? Bool != true,
                      header["isDraft"] as? Bool != true, header["isProject"] as? Bool != true,
                      header["isBestOfNSubcomposer"] as? Bool != true, header["subagentInfo"] as? [String: Any] == nil,
                      header["unifiedMode"] as? String != "chat" else { return }
                let since = Date(timeIntervalSince1970: sqlite3_column_double(q, 1) / 1000)
                let state: SessionState
                if header["hasBlockingPendingActions"] as? Bool == true {
                    state = .needsYou(.decision)
                } else if header["hasPendingPlan"] as? Bool == true {
                    state = .needsYou(.plan)
                } else {
                    switch text(q, 3) ?? header["status"] as? String {
                    case "generating": state = activeState(since: since, now: now)
                    case "aborted", "cancelled": state = .ready(stoppedEarly: true)
                    case "completed": state = .ready(stoppedEarly: false)
                    case "error", "failed": state = .needsYou(.error)
                    case "none", nil:
                        if let started = date(header["unfinishedRunAt"]) {
                            state = activeState(since: started, now: now)
                        } else if header["hasUnreadMessages"] as? Bool == true {
                            state = .ready(stoppedEarly: false)
                        } else {
                            if !hasDetails { warnings.insert(.cursor) }
                            return
                        }
                    default: state = .unknown
                    }
                }
                let workspace = header["workspaceIdentifier"] as? [String: Any]
                let uri = (workspace?["uri"] ?? workspace?["configPath"]) as? [String: Any]
                let folder = (uri?["fsPath"] ?? uri?["path"]) as? String
                let cloudID = (header["createdFromBackgroundAgent"] as? [String: Any])?["bcId"] as? String
                let key = SessionKey(app: .cursor, id: id)
                rows.append(Row(id: key, title: title(header["name"] as? String, folder: folder),
                                project: project(folder), branch: sideBranch(cursorBranch(header)), state: state,
                                since: since, link: sessionLink(for: key, hostSessionID: cloudID)))
            }
            return rows
        }
    }

    private func cursorBranch(_ header: [String: Any]) -> String? {
        if let active = (header["activeBranch"] as? [String: Any])?["branchName"] as? String { return active }
        let tracked = (header["trackedGitRepos"] as? [[String: Any]] ?? [])
            .flatMap { $0["branches"] as? [[String: Any]] ?? [] }
            .max { ($0["lastInteractionAt"] as? Double ?? 0) < ($1["lastInteractionAt"] as? Double ?? 0) }
        return tracked?["branchName"] as? String
            ?? header["committedToBranch"] as? String ?? header["createdOnBranch"] as? String
    }

    private func activeState(since: Date, now: Date) -> SessionState {
        now.timeIntervalSince(since) < 30 * 60 ? .running : .unknown
    }

    private func antigravityRows(now: Date) -> [Row] {
        catalog(.antigravity, path: ".gemini/antigravity/conversation_summaries.db",
                warning: .antigravity) { file in
            let names = try columns(file, table: "conversation_summaries")
            let optional = ["title", "workspace_uris", "killed", "not_fully_idle"].map { names.contains($0) ? $0 : "NULL" }
            var filters = ["1"]
            if names.contains("parent_conversation_id") { filters.append("coalesce(parent_conversation_id, '') = ''") }
            for flag in ["nesting_depth", "archived", "is_archived"] where names.contains(flag) {
                filters.append("coalesce(\(flag), 0) = 0")
            }
            var rows: [Row] = []
            try query(file, """
                SELECT conversation_id, status,
                    CASE WHEN typeof(last_modified_time) IN ('integer', 'real') THEN last_modified_time
                         ELSE (julianday(last_modified_time) - 2440587.5) * 86400 END,
                    \(optional.joined(separator: ", "))
                FROM conversation_summaries WHERE \(filters.joined(separator: " AND "))
                """) { q in
                guard let id = text(q, 0), !id.isEmpty, sqlite3_column_type(q, 2) != SQLITE_NULL else {
                    warnings.insert(.antigravity)
                    return
                }
                let time = sqlite3_column_double(q, 2)
                let since = Date(timeIntervalSince1970: time > 1e11 ? time / 1000 : time)
                guard now.timeIntervalSince(since) <= Self.recentWindow else { return }
                let state: SessionState
                if sqlite3_column_int(q, 5) != 0 {
                    state = .ready(stoppedEarly: true)
                } else {
                    switch text(q, 1) {
                    case "CASCADE_RUN_STATUS_RUNNING": state = activeState(since: since, now: now)
                    case "CASCADE_RUN_STATUS_WAITING_FOR_USER": state = .needsYou(.decision)
                    case "CASCADE_RUN_STATUS_IDLE":
                        state = sqlite3_column_int(q, 6) == 0 ? .ready(stoppedEarly: false) : .unknown
                    case "CASCADE_RUN_STATUS_ERROR": state = .needsYou(.error)
                    default: state = .unknown
                    }
                }
                let uris = text(q, 4).flatMap { try? JSONDecoder().decode([String].self, from: Data($0.utf8)) }
                let folder = uris?.first.flatMap { URL(string: $0)?.path(percentEncoded: false) }
                rows.append(Row(id: SessionKey(app: .antigravity, id: id), title: title(text(q, 3), folder: folder),
                                project: project(folder), state: state, since: since))
            }
            return rows
        }
    }

    @discardableResult
    private func read(_ path: String, _ sql: String, _ each: (OpaquePointer?) -> Void) -> Bool {
        let url = home.appending(path: path)
        guard exists(url, warning: .cloud) else { return false }
        do {
            try query(url, sql, each)
            return true
        } catch {
            warnings.insert(.cloud)
            return false
        }
    }

    private func query(_ url: URL, _ sql: String, _ each: (OpaquePointer?) -> Void) throws {
        var database: OpaquePointer?
        defer { sqlite3_close(database) }
        guard sqlite3_open_v2(url.path, &database, SQLITE_OPEN_READONLY, nil) == SQLITE_OK else {
            throw CocoaError(.fileReadUnknown)
        }
        sqlite3_busy_timeout(database, 250)
        var statement: OpaquePointer?
        defer { sqlite3_finalize(statement) }
        guard sqlite3_prepare_v2(database, sql, -1, &statement, nil) == SQLITE_OK else {
            throw CocoaError(.fileReadCorruptFile)
        }
        while true {
            switch sqlite3_step(statement) {
            case SQLITE_ROW: each(statement)
            case SQLITE_DONE: return
            default: throw CocoaError(.fileReadUnknown)
            }
        }
    }

    private func text(_ query: OpaquePointer?, _ column: Int32) -> String? {
        sqlite3_column_text(query, column).map { String(cString: $0) }
    }

    /// Threads Codex copied from Claude. The Claude session already has its own row.
    private func importedThreads() -> Set<String> {
        var ids: Set<String> = []
        func collect(_ value: Any) {
            if let object = value as? [String: Any] {
                if let id = object["imported_thread_id"] as? String { ids.insert(id) }
                object.values.forEach(collect)
            } else if let array = value as? [Any] {
                array.forEach(collect)
            }
        }
        let file = home.appending(path: ".codex/external_agent_session_imports.json")
        if exists(file, warning: .codex) {
            do { collect(try JSONSerialization.jsonObject(with: Data(contentsOf: file))) }
            catch { warnings.insert(.codex) }
        }
        return ids
    }

    // A missing optional app is normal. Access failures should be visible.
    private func exists(_ url: URL, warning: SessionWarning) -> Bool {
        do {
            _ = try FileManager.default.attributesOfItem(atPath: url.path)
            return true
        } catch CocoaError.fileReadNoSuchFile { return false }
          catch CocoaError.fileNoSuchFile { return false }
          catch { warnings.insert(warning); return false }
    }

    private func contents(_ folder: URL, warning: SessionWarning) -> [URL] {
        do {
            return try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
        } catch {
            if exists(folder, warning: warning) { warnings.insert(warning) }
            return []
        }
    }

    private func json(_ file: URL) -> [String: Any]? {
        (try? Data(contentsOf: file)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
    }

    private func modificationDate(_ file: URL) -> Date? {
        (try? FileManager.default.attributesOfItem(atPath: file.path))?[.modificationDate] as? Date
    }

    private func date(_ milliseconds: Any?) -> Date? {
        (milliseconds as? Double).map { Date(timeIntervalSince1970: $0 / 1000) }
    }

    private func project(_ folder: String?) -> String {
        folder.map { URL(filePath: $0).lastPathComponent } ?? "Unknown folder"
    }

    /// Leaves out the main branch, where most work happens, and "HEAD", which Claude saves when there's no branch.
    private func sideBranch(_ name: String?) -> String? {
        name.flatMap { ["", "HEAD", "main", "master"].contains($0) ? nil : $0 }
    }

    private func title(_ saved: String?, folder: String?) -> String {
        let clean = oneLine(saved ?? "", limit: 200)
        return clean.isEmpty ? folder.map { URL(filePath: $0).lastPathComponent } ?? "Untitled session" : clean
    }
}

/// The link that opens one session in its own app.
public func sessionLink(for key: SessionKey, hostSessionID: String?) -> URL? {
    switch key.app {
    case .claude:
        guard let host = hostSessionID, host.wholeMatch(of: /local_[A-Za-z0-9-]{1,64}/) != nil else { return nil }
        return URL(string: "claude://claude.ai/epitaxy/\(host)")
    case .codex:
        return UUID(uuidString: key.id).flatMap { _ in URL(string: "codex://threads/\(key.id)") }
    case .cursor:
        guard let host = hostSessionID, host.hasPrefix("bc-"),
              UUID(uuidString: String(host.dropFirst(3))) != nil else { return nil }
        return URL(string: "cursor://anysphere.cursor-deeplink/background-agent?bcId=\(host)")
    case .antigravity:
        return nil
    }
}

/// The Codex app opens its cloud chats from their web address.
func codexCloudLink(_ id: String) -> URL? {
    UUID(uuidString: id).flatMap { _ in URL(string: "https://chatgpt.com/c/\(id)") }
}

/// Flattens Markdown to one plain line, cutting between characters.
public func oneLine(_ text: String, limit: Int) -> String {
    let clean = text.split(whereSeparator: \.isNewline)
        .map { $0.replacing(/^\s*(#{1,6}|[-*>])\s+/, with: "") }
        .joined(separator: " ")
        .replacing("**", with: "").replacing("`", with: "")
        .split(whereSeparator: \.isWhitespace).joined(separator: " ")
    return clean.count > limit ? clean.prefix(limit - 1) + "…" : clean
}
