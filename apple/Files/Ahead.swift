#if os(macOS)
import Foundation

/// How much to fetch at once. macOS asks for pieces of 1 MB and rests for more than half a second after each of them,
/// so 1 GB would take ten minutes. A program that reads from front to back therefore gets more with every piece, as
/// long as the pieces arrive quickly. Whoever jumps into the middle of a file gets no more than they asked for.
final class Ahead {
    private static let most: UInt64 = 256 << 20
    private let lock = NSLock()
    /// Where the last few readers will probably go on, and with how much.
    private var readers: [(path: String, next: UInt64, length: UInt64)] = []

    /// Both ends of the answer are a multiple of `unit`, or the end of the file.
    func range(_ path: String, _ wanted: Range<UInt64>, size: UInt64, unit: UInt64) -> Range<UInt64> {
        lock.lock()
        defer { lock.unlock() }
        let start = wanted.lowerBound / unit * unit
        let length = readers.first { $0.path == path && $0.next == start }?.length ?? 0
        let end = max(wanted.upperBound, start + length)
        return start..<max(start, min((end + unit - 1) / unit * unit, size))
    }

    func arrived(_ path: String, _ range: Range<UInt64>, after seconds: TimeInterval) {
        let length = UInt64(range.count)
        let next = seconds < 1 ? length * 4 : seconds > 4 ? length / 2 : length
        lock.lock()
        defer { lock.unlock() }
        readers.removeAll { $0.path == path && ($0.next == range.lowerBound || $0.next == range.upperBound) }
        readers = [(path, range.upperBound, min(next, Self.most))] + readers.prefix(7)
    }
}
#endif
