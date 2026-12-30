//
//  RipLive.swift
//  Dub
//

import Combine

/// What moves ten times a second while a side is recorded: the clock and
/// the level. Only the recording's own panel watches it.
@MainActor
final class RipLive: ObservableObject {
    @Published var status: RipUiStatus?
}
