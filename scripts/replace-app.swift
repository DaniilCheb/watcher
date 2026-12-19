import AppKit
import Darwin

// Only replace Watcher. A folder name alone doesn't identify an app.
let identifier = "local.watcher.app"
let files = FileManager.default
func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("Watcher: \(message)\n".utf8))
    exit(1)
}

func isWatcher(_ url: URL) -> Bool {
    guard let info = NSDictionary(contentsOf: url.appendingPathComponent("Contents/Info.plist")),
          info["CFBundleIdentifier"] as? String == identifier,
          info["CFBundleExecutable"] as? String == "Watcher" else { return false }
    return files.isExecutableFile(atPath: url.appendingPathComponent("Contents/MacOS/Watcher").path)
}

func check(_ url: URL) -> Bool {
    var status = stat()
    if lstat(url.path, &status) != 0 {
        guard errno == ENOENT else { fail("Cannot inspect \(url.path).") }
        return false
    }
    guard (status.st_mode & S_IFMT) == S_IFDIR, isWatcher(url) else {
        fail("Refusing to overwrite \(url.path). Choose another folder or move the existing item first.")
    }
    return true
}

let arguments = CommandLine.arguments
guard arguments.count >= 3 else { fail("Missing destination.") }
let destination = URL(fileURLWithPath: arguments[2])
guard destination.lastPathComponent == "Watcher.app" else { fail("Expected a Watcher.app destination.") }
let replacing = check(destination)
if arguments[1] == "check" { exit(0) }
guard arguments.count == 4, ["build", "install"].contains(arguments[1]) else { fail("Invalid arguments.") }
let staged = URL(fileURLWithPath: arguments[3])
guard check(staged) else { fail("Missing staged app.") }

if arguments[1] == "install" {
    let running = NSRunningApplication.runningApplications(withBundleIdentifier: identifier)
    for app in running { app.terminate() }
    let deadline = Date().addingTimeInterval(5)
    while running.contains(where: { !$0.isTerminated }) {
        if Date() >= deadline { fail("Quit Watcher and run the installer again.") }
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
    }
}

// Both paths are on the same volume. Leave the old copy intact if the swap fails.
guard check(destination) == replacing,
      renamex_np(staged.path, destination.path, UInt32(replacing ? RENAME_SWAP : RENAME_EXCL)) == 0 else {
    fail("Couldn’t replace \(destination.path). Check the destination and its permissions.")
}
