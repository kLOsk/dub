//
//  UpdateFetch.swift
//  Dub
//
//  One file off the net into a folder of ours, saying how far it is.
//

import Foundation

enum UpdateFetch {
    static func file(
        _ address: URL, with session: URLSession, progress: @escaping @Sendable (Double) -> Void
    ) async throws -> URL {
        let holder = Holder()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { answer in
                let task = session.downloadTask(with: address) { file, response, _ in
                    holder.watch = nil
                    // The file is gone as soon as this returns.
                    let kept = FileManager.default.temporaryDirectory
                        .appendingPathComponent("Dub-\(UUID().uuidString).zip")
                    guard let file, (response as? HTTPURLResponse)?.statusCode == 200,
                          (try? FileManager.default.moveItem(at: file, to: kept)) != nil
                    else { return answer.resume(throwing: UpdateFault.notLoaded) }
                    answer.resume(returning: kept)
                }
                holder.watch = task.progress.observe(\.fractionCompleted) { now, _ in
                    progress(now.fractionCompleted)
                }
                holder.start(task)
            }
        } onCancel: {
            holder.cancel()
        }
    }

    /// The running download, reachable from the cancel button's thread.
    private final class Holder: @unchecked Sendable {
        private let lock = NSLock()
        private var task: URLSessionTask?
        private var cancelled = false
        private var watching: NSKeyValueObservation?

        var watch: NSKeyValueObservation? {
            get { lock.withLock { watching } }
            set { lock.withLock { watching = newValue } }
        }

        func start(_ task: URLSessionTask) {
            lock.withLock {
                self.task = task
                task.resume()
                if cancelled { task.cancel() }
            }
        }

        func cancel() {
            lock.withLock {
                cancelled = true
                task?.cancel()
            }
        }
    }
}
