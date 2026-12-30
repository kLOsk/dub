//
//  OnboardingRig.swift
//  Dub
//

/// What is plugged in, as far as the welcome guide speaks of it.
enum OnboardingRig: Equatable {
    /// Turntables on an interface.
    case turntables
    /// A controller in place of turntables and mixer.
    case controller
    /// Nothing: Prep, on the Mac's own output.
    case none
}
