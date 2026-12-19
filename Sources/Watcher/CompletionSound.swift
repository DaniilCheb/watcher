import AppKit
import AVFoundation

@MainActor
enum CompletionSound {
    static let preference = "playCompletionSound"
    private static var player: AVAudioPlayer?

    static func play() {
        // Use the normal audio output and retain the player through playback.
        let url = URL(filePath: "/System/Library/Sounds/Glass.aiff")
        do {
            let sound = try AVAudioPlayer(contentsOf: url)
            sound.volume = 0.9
            player = sound
            if sound.play() { return }
        } catch {
            NSLog("Watcher could not load its completion sound: %@", error.localizedDescription)
        }
        NSSound.beep()
    }
}
